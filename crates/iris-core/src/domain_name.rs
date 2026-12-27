//! Validation of domain names given by users.

/// A syntactically valid DNS domain: 1–253 chars, no
/// whitespace, no `@`, at least one dot-separated label, each label 1–63 chars of
/// `[A-Za-z0-9-]` not starting or ending with `-`. Comparison is case-insensitive.
#[must_use]
pub fn is_valid_domain(d: &str) -> bool {
    let d = d.trim();
    if d.is_empty() || d.len() > 253 || d.contains('@') || d.contains(char::is_whitespace) {
        return false;
    }
    let labels: Vec<&str> = d.trim_end_matches('.').split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}
