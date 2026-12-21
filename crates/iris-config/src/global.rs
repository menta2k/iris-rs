//! Global settings (T014): the deployment-level policy knobs stored as a DB
//! singleton and edited in the UI (spec FR-036). Stored values take precedence
//! over process-config defaults at render time.
//!
//! This module defines the resolution *interface*; the persisted struct and its
//! full field set land with the US7 data layer. Keeping the resolver here lets
//! `iris-policy` depend on a stable shape without depending on `iris-db`.

/// How a global-settings value is resolved: the stored DB value if present,
/// otherwise the process-config fallback.
#[must_use]
pub fn resolve<T: Clone>(stored: Option<T>, process_default: T) -> T {
    stored.unwrap_or(process_default)
}

/// Marker trait implemented by the (US7) persisted `GlobalSettings` to feed the
/// `ConfigSnapshot` resolver. Declared now so render-time code can be written
/// against it; the concrete type arrives with migration T100.
pub trait GlobalSettingsSource {
    /// Default outbound EHLO hostname override, if set.
    fn egress_ehlo_domain(&self) -> Option<String>;
    /// Domain that captures async DSNs, if set.
    fn bounce_domain(&self) -> Option<String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Stored;
    impl GlobalSettingsSource for Stored {
        fn egress_ehlo_domain(&self) -> Option<String> {
            Some("mail.example.com".into())
        }
        fn bounce_domain(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn resolve_prefers_stored_then_falls_back() {
        assert_eq!(resolve(Some(5), 1), 5);
        assert_eq!(resolve(None, 1), 1);
        assert_eq!(resolve(Some("a".to_string()), "b".to_string()), "a");
    }

    #[test]
    fn global_settings_source_reads_through() {
        let s = Stored;
        assert_eq!(s.egress_ehlo_domain().as_deref(), Some("mail.example.com"));
        assert_eq!(s.bounce_domain(), None);
    }
}
