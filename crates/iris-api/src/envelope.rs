//! The consistent success response envelope: `{ "data": ..., "meta"?: {...} }`.

use serde::Serialize;

/// Pagination metadata for list responses.
#[derive(Debug, Clone, Serialize)]
pub struct Meta {
    pub total: u64,
    pub page: u32,
    pub page_size: u32,
}

/// A success envelope wrapping a payload and optional metadata.
#[derive(Debug, Clone, Serialize)]
pub struct Envelope<T: Serialize> {
    pub data: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

impl<T: Serialize> Envelope<T> {
    pub fn new(data: T) -> Self {
        Self { data, meta: None }
    }

    pub fn paged(data: T, total: u64, page: u32, page_size: u32) -> Self {
        Self {
            data,
            meta: Some(Meta {
                total,
                page,
                page_size,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_omits_meta_and_paged_includes_it() {
        let bare = serde_json::to_value(Envelope::new(vec![1, 2, 3])).unwrap();
        assert_eq!(bare["data"], serde_json::json!([1, 2, 3]));
        assert!(bare.get("meta").is_none(), "meta must be omitted when None");

        let paged = serde_json::to_value(Envelope::paged(vec![1], 42, 2, 25)).unwrap();
        assert_eq!(paged["meta"]["total"], 42);
        assert_eq!(paged["meta"]["page"], 2);
        assert_eq!(paged["meta"]["page_size"], 25);
    }
}
