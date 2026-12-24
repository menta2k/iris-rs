//! Pure observation parsers (spec 005 data-model.md: Observation). Everything here is
//! side-effect-free and unit-tested; the providers call these on bytes they fetch from
//! `/metrics`, logs, maildir `stat`, the webhook receiver, and rendered policy.

use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// Sum every Prometheus series whose metric name equals `name` (labels ignored), as i64.
/// Returns None if the metric is absent. Handles `# HELP`/`# TYPE` comment lines.
pub fn parse_metric_sum(text: &str, name: &str) -> Option<i64> {
    let mut total: Option<f64> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // `name{labels} value` or `name value`
        let (series, value) = match line.rsplit_once(char::is_whitespace) {
            Some(v) => v,
            None => continue,
        };
        let series_name = series.split('{').next().unwrap_or(series).trim();
        if series_name != name {
            continue;
        }
        if let Ok(v) = value.trim().parse::<f64>() {
            total = Some(total.unwrap_or(0.0) + v);
        }
    }
    total.map(|v| v as i64)
}

/// Whether the log text contains `pattern` (substring, case-sensitive).
pub fn log_contains(haystack: &str, pattern: &str) -> bool {
    haystack.contains(pattern)
}

/// A maildir file's permission bits are secure when group/other have no access
/// (mode & 0o077 == 0), i.e. 0o600 for files, 0o700 for dirs.
pub fn is_secure_mode(mode: u32) -> bool {
    mode & 0o077 == 0
}

/// Parse an octal mode from `stat -c %a` output (e.g. "600" or "0600").
pub fn parse_octal_mode(stat_output: &str) -> Option<u32> {
    let t = stat_output.trim();
    u32::from_str_radix(t, 8).ok()
}

/// Verify an `hmac-sha256` signature, accepting either hex or base64 encoding of the digest.
pub fn verify_hmac_sha256(secret: &[u8], body: &[u8], provided: &str) -> bool {
    let mut mac = match HmacSha256::new_from_slice(secret) {
        Ok(m) => m,
        Err(_) => return false,
    };
    mac.update(body);
    let digest = mac.finalize().into_bytes();
    let hex = hex_encode(&digest);
    let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    let provided = provided.trim().trim_start_matches("sha256=");
    constant_eq(provided.as_bytes(), hex.as_bytes())
        || constant_eq(provided.as_bytes(), b64.as_bytes())
}

/// Hex-encode the SHA-256 of `bytes` (used for loaded-policy checksum, FR-005).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Length-independent equality that does not early-return on the first differing byte.
fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_sum_aggregates_series() {
        let text = "\
# HELP delivered total
# TYPE delivered counter
delivered{node=\"a\"} 3
delivered{node=\"b\"} 4
other 9
";
        assert_eq!(parse_metric_sum(text, "delivered"), Some(7));
        assert_eq!(parse_metric_sum(text, "other"), Some(9));
        assert_eq!(parse_metric_sum(text, "absent"), None);
    }

    #[test]
    fn metric_sum_handles_no_labels() {
        assert_eq!(parse_metric_sum("count 5", "count"), Some(5));
    }

    #[test]
    fn log_contains_substring() {
        assert!(log_contains(
            "... config change detected ...",
            "config change detected"
        ));
        assert!(!log_contains("nothing here", "error"));
    }

    #[test]
    fn secure_mode_checks() {
        assert!(is_secure_mode(0o600));
        assert!(is_secure_mode(0o700));
        assert!(!is_secure_mode(0o644));
        assert!(!is_secure_mode(0o660));
    }

    #[test]
    fn octal_mode_parsing() {
        assert_eq!(parse_octal_mode("600"), Some(0o600));
        assert_eq!(parse_octal_mode("0600\n"), Some(0o600));
        assert_eq!(parse_octal_mode("xyz"), None);
    }

    #[test]
    fn hmac_verifies_hex_and_base64_and_rejects_tamper() {
        let secret = b"topsecret";
        let body = b"message/rfc822 raw bytes";
        let mut mac = HmacSha256::new_from_slice(secret).unwrap();
        mac.update(body);
        let digest = mac.finalize().into_bytes();
        let hex = hex_encode(&digest);
        let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
        assert!(verify_hmac_sha256(secret, body, &hex));
        assert!(verify_hmac_sha256(secret, body, &format!("sha256={hex}")));
        assert!(verify_hmac_sha256(secret, body, &b64));
        assert!(!verify_hmac_sha256(secret, b"tampered", &hex));
        assert!(!verify_hmac_sha256(b"wrong-key", body, &hex));
    }

    #[test]
    fn sha256_hex_known_vector() {
        // SHA-256("abc")
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
