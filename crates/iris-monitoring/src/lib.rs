//! `iris-monitoring` — inbox-placement monitoring (US6). A [`MailboxFetcher`]
//! abstracts the IMAP/POP3 fetch so the worker + tests depend on a trait, not a
//! live mailbox. Decrypted credentials exist only in memory, never persisted
//! or logged (spec FR-034, FR-046).

use async_trait::async_trait;
use iris_core::DomainResult;

mod imap;
mod pop3;
mod protocol;
pub mod stub;
pub mod tls;

pub use protocol::ProtocolFetcher;
pub use stub::StubFetcher;

/// Where a probe message landed in the monitored mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Inbox,
    Spam,
    Missing,
    /// It arrived, but the protocol does not say in which folder.
    Unknown,
}

/// A probe that arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    pub token: String,
    pub placement: Placement,
    /// The message as received.
    pub raw: String,
}

impl Placement {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Placement::Inbox => "inbox",
            Placement::Spam => "spam",
            Placement::Missing => "missing",
            Placement::Unknown => "unknown",
        }
    }
}

/// In-memory credentials for a single connect. Dropped after use.
#[derive(Clone)]
pub struct MailboxCredentials {
    /// `imap` or `pop3`, both over TLS.
    pub protocol: String,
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

/// Looks for probes in a mailbox. Errors say what is wrong with the mailbox.
#[async_trait]
pub trait MailboxFetcher: Send + Sync {
    /// Connect + authenticate only (used by account "verify").
    async fn verify(&self, creds: &MailboxCredentials) -> DomainResult<()>;
    /// The probes among `tokens` that have arrived. A probe has its token in the
    /// subject.
    async fn find(
        &self,
        creds: &MailboxCredentials,
        tokens: &[String],
    ) -> DomainResult<Vec<Arrival>>;
}
