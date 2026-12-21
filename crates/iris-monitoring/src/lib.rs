//! `iris-monitoring` — inbox-placement monitoring (US6). A [`MailboxFetcher`]
//! abstracts the IMAP/POP3 fetch so the worker + tests depend on a trait, not a
//! live mailbox. Decrypted credentials exist only in memory, never persisted
//! or logged (spec FR-034, FR-046).

use async_trait::async_trait;
use iris_core::DomainResult;

pub mod imap;
pub mod pop3;
pub mod stub;
pub mod tls;

pub use imap::ImapFetcher;
pub use pop3::Pop3Fetcher;
pub use stub::StubFetcher;

/// Where a probe message landed in the monitored mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Inbox,
    Spam,
    Missing,
}

impl Placement {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Placement::Inbox => "inbox",
            Placement::Spam => "spam",
            Placement::Missing => "missing",
        }
    }
}

/// In-memory credentials for a single connect. Dropped after use.
#[derive(Clone)]
pub struct MailboxCredentials {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for MailboxCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the password.
        f.debug_struct("MailboxCredentials")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Fetch a probe's placement by searching the mailbox for its unique token.
#[async_trait]
pub trait MailboxFetcher: Send + Sync {
    /// Connect + authenticate only (used by account "verify").
    async fn verify(&self, creds: &MailboxCredentials) -> DomainResult<()>;
    /// Locate the message carrying `token`; determine inbox vs spam vs missing,
    /// returning the placement and the raw message (when found).
    async fn fetch_placement(
        &self,
        creds: &MailboxCredentials,
        token: &str,
    ) -> DomainResult<(Placement, Option<String>)>;
}
