//! Shared server-side pagination + search for list endpoints.
//!
//! Many list handlers map their rows to `serde_json::Value` already. Rather than
//! push pagination into every repository method (several of which also feed the
//! policy renderer and must return the full set), this applies a uniform page +
//! search over the materialized rows at the handler boundary: the browser only
//! ever receives one page, and the search spans every field of each row.
//!
//! High-volume tables (mail records, audit, …) keep their DB-level pagination;
//! this is for the bounded config/deliverability lists.

use serde::Deserialize;
use serde_json::{json, Value};

const DEFAULT_PAGE_SIZE: u32 = 25;
const MAX_PAGE_SIZE: u32 = 200;

/// Database-backed lists keep their historical default of 50 rows.
#[derive(Debug, Default, Deserialize)]
pub struct AdminQuery {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub q: Option<String>,
}

impl AdminQuery {
    #[must_use]
    pub fn search(self) -> iris_core::model::Search {
        let defaults = iris_core::Pagination::default();
        iris_core::model::Search::new(
            iris_core::Pagination {
                page: self.page.unwrap_or(defaults.page),
                page_size: self.page_size.unwrap_or(defaults.page_size),
            },
            self.q,
        )
    }
}

/// Query string for a paginated, searchable list: `?page=&page_size=&q=`.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub q: Option<String>,
}

impl ListQuery {
    #[must_use]
    pub fn page(&self) -> u32 {
        self.page.unwrap_or(1).max(1)
    }

    #[must_use]
    pub fn page_size(&self) -> u32 {
        self.page_size
            .unwrap_or(DEFAULT_PAGE_SIZE)
            .clamp(1, MAX_PAGE_SIZE)
    }

    /// Normalized, lower-cased search needle; `None` when blank.
    #[must_use]
    pub fn search(&self) -> Option<String> {
        self.q
            .as_ref()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
    }
}

/// Filter `items` by the search needle, then slice the requested page and wrap
/// it in the standard `{ data, meta }` envelope.
#[must_use]
pub fn paginate(items: Vec<Value>, q: &ListQuery) -> Value {
    let filtered: Vec<Value> = match q.search() {
        Some(needle) => items
            .into_iter()
            .filter(|it| value_contains(it, &needle))
            .collect(),
        None => items,
    };
    let total = filtered.len();
    let page = q.page();
    let page_size = q.page_size();
    let offset = ((page - 1) as usize).saturating_mul(page_size as usize);
    let data: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(page_size as usize)
        .collect();
    json!({
        "data": data,
        "meta": { "total": total, "page": page, "page_size": page_size },
    })
}

/// Whether any (possibly nested) scalar within `v` contains the needle.
fn value_contains(v: &Value, needle: &str) -> bool {
    match v {
        Value::String(s) => s.to_lowercase().contains(needle),
        Value::Number(n) => n.to_string().contains(needle),
        Value::Bool(b) => b.to_string() == needle,
        Value::Array(a) => a.iter().any(|x| value_contains(x, needle)),
        Value::Object(m) => m.values().any(|x| value_contains(x, needle)),
        Value::Null => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Value> {
        (0..10)
            .map(|i| json!({ "name": format!("item-{i}"), "n": i, "tag": if i % 2 == 0 { "even" } else { "odd" } }))
            .collect()
    }

    fn q(page: u32, page_size: u32, needle: Option<&str>) -> ListQuery {
        ListQuery {
            page: Some(page),
            page_size: Some(page_size),
            q: needle.map(str::to_string),
        }
    }

    #[test]
    fn slices_requested_page() {
        let out = paginate(rows(), &q(2, 3, None));
        assert_eq!(out["meta"]["total"], 10);
        assert_eq!(out["data"].as_array().unwrap().len(), 3);
        assert_eq!(out["data"][0]["name"], "item-3");
    }

    #[test]
    fn search_filters_then_counts() {
        let out = paginate(rows(), &q(1, 50, Some("even")));
        assert_eq!(out["meta"]["total"], 5, "only even rows match");
        assert_eq!(out["data"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn search_matches_numbers_and_is_case_insensitive() {
        assert_eq!(
            paginate(rows(), &q(1, 50, Some("ITEM-7")))["meta"]["total"],
            1
        );
        assert_eq!(paginate(rows(), &q(1, 50, Some("7")))["meta"]["total"], 1);
    }

    #[test]
    fn blank_search_returns_all() {
        assert_eq!(
            paginate(rows(), &q(1, 50, Some("   ")))["meta"]["total"],
            10
        );
    }
}
