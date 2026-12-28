//! Keys with which programs call the API as the user who made them (spec 025).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::{DomainError, DomainResult};

pub const MAX_KEYS_PER_USER: i64 = 20;
const MAX_NAME_CHARS: usize = 100;
const MAX_DAYS: i64 = 3650;

/// What may be shown of a key.
#[derive(Debug, Clone, Serialize)]
pub struct ApiKey {
    pub id: Uuid,
    pub name: String,
    /// Its first characters, to recognise it.
    pub hint: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expired: bool,
}

#[derive(Debug, Clone)]
pub struct NewApiKey {
    pub name: String,
    pub hint: String,
    pub hash: Vec<u8>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// A valid key with its user, as the user is now.
#[derive(Debug, Clone)]
pub struct KeyUser {
    pub key_id: Uuid,
    pub key_name: String,
    pub user_id: Uuid,
    pub email: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

#[async_trait]
pub trait ApiKeyRepository: Send + Sync {
    async fn list(&self, user: Uuid) -> DomainResult<Vec<ApiKey>>;
    async fn create(&self, user: Uuid, key: NewApiKey) -> DomainResult<ApiKey>;
    /// Returns the key that is gone, or `None` if the user has no such key.
    async fn delete(&self, user: Uuid, key: Uuid) -> DomainResult<Option<ApiKey>>;
    /// `None` if the key is unknown or expired, or its user disabled. Notes its use.
    async fn authenticate(&self, hash: &[u8]) -> DomainResult<Option<KeyUser>>;
}

/// The name as it is stored.
///
/// # Errors
/// It is empty, too long or has control characters.
pub fn check_name(name: &str) -> DomainResult<String> {
    let name = name.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(DomainError::validation(format!(
            "name: use 1 to {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(name.to_string())
}

/// When a key ends that is made now.
///
/// # Errors
/// The number of days is out of range.
pub fn expiry(days: Option<i64>, now: DateTime<Utc>) -> DomainResult<Option<DateTime<Utc>>> {
    match days {
        None => Ok(None),
        Some(days) if (1..=MAX_DAYS).contains(&days) => {
            Ok(Some(now + chrono::Duration::days(days)))
        }
        Some(_) => Err(DomainError::validation(format!(
            "expires_in_days: use 1 to {MAX_DAYS}, or leave it out"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_limited() {
        assert_eq!(check_name("  ci  ").unwrap(), "ci");
        assert!(check_name(&"ü".repeat(100)).is_ok());
        for bad in ["", "   ", "a\nb", &"x".repeat(101)] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_expiry_is_in_the_future() {
        let now = Utc::now();
        assert_eq!(expiry(None, now).unwrap(), None);
        assert_eq!(
            expiry(Some(1), now).unwrap(),
            Some(now + chrono::Duration::days(1))
        );
        for bad in [0, -1, 3651, i64::MAX] {
            assert!(expiry(Some(bad), now).is_err(), "{bad}");
        }
    }
}
