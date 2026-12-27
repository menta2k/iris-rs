//! DKIM TXT record parsing and configured-key matching.
//!
//! A published DKIM record looks like `v=DKIM1; k=rsa; p=<base64 DER public key>`. We extract the
//! `p=` value and compare it to iris's configured public key for the selector, after normalizing
//! both to their base-64 key body (stripping PEM armor and all whitespace). See research.md §2.

/// Parse the `p=` public-key tag out of a DKIM TXT record, if present and non-empty.
pub fn published_key(txt: &str) -> Option<String> {
    for tag in txt.split(';') {
        let tag = tag.trim();
        if let Some(rest) = tag.strip_prefix("p=").or_else(|| tag.strip_prefix("P=")) {
            let v = rest.trim();
            if v.is_empty() {
                return None; // p= with empty value = revoked key
            }
            return Some(normalize_key(v));
        }
    }
    None
}

/// Whether a TXT record is a DKIM key record. `v=DKIM1` is recommended, not required.
pub fn is_dkim_record(txt: &str) -> bool {
    let value = |name: &str| {
        txt.split(';')
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim())
    };
    value("v").map_or(value("p").is_some(), |v| v.eq_ignore_ascii_case("DKIM1"))
}

/// Normalize a public key to a comparable form: strip PEM armor lines and all whitespace, leaving
/// just the base-64 body. Works for both a bare DKIM `p=` value and a PEM-wrapped configured key.
pub fn normalize_key(key: &str) -> String {
    key.lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Compare a published `p=` key against the configured key (both normalized).
pub fn keys_match(published_p: &str, configured: &str) -> bool {
    !published_p.is_empty() && published_p == normalize_key(configured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_matches_key() {
        let configured =
            "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkq\nhkiG9w0=\n-----END PUBLIC KEY-----";
        let txt = "v=DKIM1; k=rsa; p=MIIBIjANBgkqhkiG9w0=";
        assert!(is_dkim_record(txt) && is_dkim_record("k=rsa; p=AAAA"));
        assert!(!is_dkim_record("v=spf1 -all") && !is_dkim_record("p"));
        let p = published_key(txt).unwrap();
        assert!(keys_match(&p, configured));
    }

    #[test]
    fn mismatch_and_revoked() {
        assert!(!keys_match(
            &published_key("v=DKIM1; p=AAAA").unwrap(),
            "BBBB"
        ));
        assert_eq!(published_key("v=DKIM1; p="), None); // revoked
        assert_eq!(published_key("v=spf1 -all"), None); // not dkim
    }
}
