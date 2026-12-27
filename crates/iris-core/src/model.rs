//! Shared value types used across domains.

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// A validated email address (minimal structural check; full RFC validation is
/// not the goal — reject the obviously-wrong at the boundary).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Email(String);

impl Email {
    /// # Errors
    /// Returns a validation [`DomainError`] when `raw` is not a plausible address.
    pub fn parse(raw: impl Into<String>) -> Result<Self, DomainError> {
        let raw = raw.into();
        let trimmed = raw.trim();
        let valid = trimmed.len() >= 3
            && trimmed.len() <= 320
            && matches!(trimmed.split_once('@'), Some((local, domain))
                if !local.is_empty() && domain.contains('.') && !domain.starts_with('.'));
        if valid {
            Ok(Self(trimmed.to_ascii_lowercase()))
        } else {
            Err(DomainError::validation(format!(
                "invalid email address: {raw:?}"
            )))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A page request. `page` is 1-based.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Pagination {
    pub page: u32,
    pub page_size: u32,
}

impl Default for Pagination {
    fn default() -> Self {
        Self {
            page: 1,
            page_size: 50,
        }
    }
}

impl Pagination {
    pub const MAX_PAGE_SIZE: u32 = 200;

    /// Clamp into the allowed range (page >= 1, 1 <= page_size <= MAX).
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            page: self.page.max(1),
            page_size: self.page_size.clamp(1, Self::MAX_PAGE_SIZE),
        }
    }

    /// Zero-based offset for SQL `OFFSET`.
    #[must_use]
    pub fn offset(self) -> u64 {
        let c = self.clamped();
        u64::from(c.page - 1) * u64::from(c.page_size)
    }

    /// `LIMIT` value.
    #[must_use]
    pub fn limit(self) -> u64 {
        u64::from(self.clamped().page_size)
    }
}

/// A bounded page and optional literal substring. Repositories apply the
/// substring to visible columns before counting and paging.
#[derive(Debug, Clone)]
pub struct Search {
    page: Pagination,
    query: Option<String>,
}

impl Search {
    #[must_use]
    pub fn new(page: Pagination, query: Option<String>) -> Self {
        Self {
            page: page.clamped(),
            query: query.map(|q| q.trim().to_owned()).filter(|q| !q.is_empty()),
        }
    }

    #[must_use]
    pub fn page(&self) -> Pagination {
        self.page
    }

    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.query.as_deref()
    }
}

/// A paginated result envelope used by list use cases.
#[derive(Debug, Clone)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_parse_accepts_and_normalizes() {
        let e = Email::parse("  User@Example.COM ").unwrap();
        assert_eq!(e.as_str(), "user@example.com");
    }

    #[test]
    fn email_parse_rejects_malformed() {
        for bad in [
            "",
            "no-at",
            "a@b",
            "@example.com",
            "user@.com",
            "user@example",
        ] {
            assert!(Email::parse(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn pagination_clamps_offset_and_limit() {
        assert_eq!(Pagination::default().page, 1);
        let p = Pagination {
            page: 0,
            page_size: 0,
        }
        .clamped();
        assert_eq!(p.page, 1);
        assert_eq!(p.page_size, 1);

        let big = Pagination {
            page: 3,
            page_size: 9999,
        };
        assert_eq!(big.clamped().page_size, Pagination::MAX_PAGE_SIZE);
        assert_eq!(big.limit(), u64::from(Pagination::MAX_PAGE_SIZE));
        // page 3 at max size → offset = 2 * 200.
        assert_eq!(big.offset(), 2 * u64::from(Pagination::MAX_PAGE_SIZE));

        let first = Pagination {
            page: 1,
            page_size: 25,
        };
        assert_eq!(first.offset(), 0);
        assert_eq!(first.limit(), 25);
    }

    #[test]
    fn search_clamps_and_preserves_literal_substrings() {
        let request = Pagination {
            page: 0,
            page_size: u32::MAX,
        };
        let search = Search::new(request, Some("  Ab%_  ".into()));
        assert_eq!(search.page().page, 1);
        assert_eq!(search.page().page_size, Pagination::MAX_PAGE_SIZE);
        assert_eq!(search.query(), Some("Ab%_"));
        assert_eq!(Search::new(request, Some("  ".into())).query(), None);
    }

    #[test]
    fn page_holds_items_and_counts() {
        let page = Page {
            items: vec![1, 2, 3],
            total: 10,
            page: 2,
            page_size: 3,
        };
        assert_eq!(page.items.len(), 3);
        assert_eq!(page.total, 10);
        assert_eq!(page.page, 2);
    }
}
