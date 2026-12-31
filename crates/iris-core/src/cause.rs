//! Why a delivery failed (spec 037). The cause decides what happens to the recipient;
//! the operator sets a policy per cause instead of a pattern per provider's wording.

use serde::{Deserialize, Serialize};

use crate::bounce_fault::{status_codes, without_addresses};

/// The reason a delivery failed, final or put off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    DomainMissing,
    MailboxMissing,
    MailboxFull,
    MailboxDisabled,
    /// Refused as spam or by a policy of the receiver.
    Content,
    /// Our IP address or domain is blocked or not trusted.
    SenderBlocked,
    Temporary,
    Unknown,
}

impl Cause {
    pub const ALL: [Self; 8] = [
        Self::DomainMissing,
        Self::MailboxMissing,
        Self::MailboxFull,
        Self::MailboxDisabled,
        Self::Content,
        Self::SenderBlocked,
        Self::Temporary,
        Self::Unknown,
    ];

    /// The name in the database and the API.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DomainMissing => "domain_missing",
            Self::MailboxMissing => "mailbox_missing",
            Self::MailboxFull => "mailbox_full",
            Self::MailboxDisabled => "mailbox_disabled",
            Self::Content => "content",
            Self::SenderBlocked => "sender_blocked",
            Self::Temporary => "temporary",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == name)
    }

    /// For people.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::DomainMissing => "Domain does not exist",
            Self::MailboxMissing => "Mailbox does not exist",
            Self::MailboxFull => "Mailbox full",
            Self::MailboxDisabled => "Mailbox disabled",
            Self::Content => "Refused as spam or by policy",
            Self::SenderBlocked => "Our IP or domain is blocked",
            Self::Temporary => "Temporary",
            Self::Unknown => "Not recognised",
        }
    }

    /// Only the recipient's own state may suppress them: a blocked sending IP would
    /// otherwise suppress every valid address it was refused for.
    #[must_use]
    pub fn can_suppress(self) -> bool {
        matches!(
            self,
            Self::DomainMissing | Self::MailboxMissing | Self::MailboxFull | Self::MailboxDisabled
        )
    }
}

/// What KumoMTA says when the name service knows no such domain.
const NXDOMAIN: &str = "nxdomain";
/// How Iris's own refusal of a missing domain starts, after the codes.
pub const OWN_DOMAIN_REFUSAL: &str = "iris: domain";
/// How the bounce starts with which Iris ends waiting mail of a suppressed recipient.
pub const OWN_ENDING: &str = "iris: recipient is suppressed";
/// KumoMTA gave a message up because of its age.
const EXPIRED: &str = "exceeds max_age";

const SENDER: &[&str] = &[
    "blocked using",
    "helo",
    "ehlo",
    "spf",
    "dkim",
    "block list",
    "blocklist",
    "blacklist",
    "dnsbl",
    "spamhaus",
    "banned",
    "reputation",
    "dmarc",
    "unauthenticated",
    "ptr record",
    "reverse dns",
    "rdns",
    "sender address",
    "sender domain",
    "sender rejected",
    "sender verif",
    "your ip",
    "originating from your",
    "user complaints",
    "unexpected volume",
];
const DOMAIN: &[&str] = &[
    "null mx",
    "domain not found",
    "host or domain name not found",
    "host not found",
    "no mail hosts for domain",
    "bad destination system",
    "domain does not exist",
    "no such domain",
    "accepts no mail",
];
const FULL: &[&str] = &[
    "out of storage space",
    "mailbox full",
    "mailbox is full",
    "inbox is full",
    "quota",
    "storage allocation",
    "mailbox size limit",
];
const DISABLED: &[&str] = &[
    "disabled",
    "inactive",
    "discontinued",
    "suspended",
    "deactivated",
    "no longer active",
    "account closed",
];
const MISSING: &[&str] = &[
    "user unknown",
    "unknown user",
    "unknown recipient",
    "no such user",
    "no such recipient",
    "no such mailbox",
    "user not found",
    "recipient not found",
    "recipientnotfound",
    "does not exist",
    "doesn't exist",
    "doesn't have a",
    "invalid recipient",
    "invalid mailbox",
    "mailbox unavailable",
    "mailbox not found",
    "unrouteable address",
    "unroutable address",
    "recipient address rejected: access denied",
];
const CONTENT: &[&str] = &[
    "spam",
    "unsolicited",
    "virus",
    "malware",
    "content",
    "message size",
    "too large",
    "relaying denied",
    "relay access denied",
    "delivery requirements",
];

/// Codes that say nothing by themselves, so the wording decides.
const GENERIC: [(u16, u16); 3] = [(0, 0), (5, 0), (4, 4)];
/// The sender's address or its authentication.
const SENDER_CODES: [(u16, u16); 11] = [
    (1, 7),
    (1, 8),
    (7, 20),
    (7, 21),
    (7, 22),
    (7, 23),
    (7, 24),
    (7, 25),
    (7, 26),
    (7, 27),
    (7, 509),
];
/// Security and policy: about the sender or the message, whatever else the words suggest.
const POLICY_SUBJECT: u16 = 7;
/// What names the recipient so plainly that it is believed even with a policy code.
const PLAINLY_MISSING: &[&str] = &[
    "user unknown",
    "unknown user",
    "unknown recipient",
    "no such user",
    "no such recipient",
    "no such mailbox",
    "user not found",
    "recipient not found",
    "mailbox not found",
];

/// The cause of the failure this answer reports. The enhanced status code decides first,
/// then the wording; wording that blames the sender wins over both.
#[must_use]
pub fn recognise(answer: &str) -> Cause {
    let text = without_addresses(&answer.to_lowercase());
    if text.is_empty() {
        return Cause::Unknown;
    }
    let says = |phrases: &[&str]| phrases.iter().any(|p| text.contains(p));
    if text.contains(OWN_ENDING) {
        return Cause::Unknown;
    }
    if text.contains(EXPIRED) {
        return Cause::Temporary;
    }
    if text.contains(NXDOMAIN) || text.contains(OWN_DOMAIN_REFUSAL) {
        return Cause::DomainMissing;
    }
    let code = status_codes(&text)
        .map(|(_, subject, detail)| (subject, detail))
        .find(|code| !GENERIC.contains(code));
    if says(SENDER) || code.is_some_and(|c| SENDER_CODES.contains(&c)) {
        return Cause::SenderBlocked;
    }
    if class_of(&text) == Some(4) {
        // Put off: only a full mailbox says something about the recipient, and a code
        // about something else than a mailbox means a limit of the server or for us.
        let mailbox = code.is_none_or(|(subject, _)| subject == 2);
        return if code == Some((2, 2)) || (mailbox && says(FULL)) {
            Cause::MailboxFull
        } else {
            Cause::Temporary
        };
    }
    by_code(code, &text).unwrap_or_else(|| by_wording(code, &says))
}

/// What a specific code of a final failure means.
fn by_code(code: Option<(u16, u16)>, text: &str) -> Option<Cause> {
    Some(match code? {
        (2, 2) => Cause::MailboxFull,
        (2, 1) => Cause::MailboxDisabled,
        (1, 1 | 3 | 6) => Cause::MailboxMissing,
        (1, 2) => Cause::DomainMissing,
        // RFC 7505 means a null MX; Microsoft means an unknown recipient.
        (1, 10) if text.contains("null mx") => Cause::DomainMissing,
        (1, 10) => Cause::MailboxMissing,
        (3, 4) => Cause::Content,
        _ => return None,
    })
}

fn by_wording(code: Option<(u16, u16)>, says: &dyn Fn(&[&str]) -> bool) -> Cause {
    if code.is_some_and(|(subject, _)| subject == POLICY_SUBJECT) {
        return if says(PLAINLY_MISSING) {
            Cause::MailboxMissing
        } else {
            Cause::Content
        };
    }
    if says(DOMAIN) {
        Cause::DomainMissing
    } else if says(FULL) {
        Cause::MailboxFull
    } else if says(DISABLED) {
        Cause::MailboxDisabled
    } else if says(MISSING) {
        Cause::MailboxMissing
    } else if says(CONTENT) {
        Cause::Content
    } else {
        Cause::Unknown
    }
}

/// 4 (put off) or 5 (final): from the enhanced code, else from the reply code.
fn class_of(text: &str) -> Option<u8> {
    if let Some((class, _, _)) = status_codes(text).next() {
        return Some(class);
    }
    let reply = text.split(|c: char| !c.is_ascii_digit()).next()?;
    match (reply.len(), reply.as_bytes().first()) {
        (3, Some(b'4')) => Some(4),
        (3, Some(b'5')) => Some(5),
        _ => None,
    }
}

/// Whether this is the bounce with which Iris itself ended waiting mail: it says nothing
/// new about the recipient.
#[must_use]
pub fn is_own_ending(answer: &str) -> bool {
    answer.to_lowercase().contains(OWN_ENDING)
}

/// Whether the answer is that of our own name lookup for this domain, which alone proves
/// that the whole domain is gone. What another server says is about the address it was
/// asked for; the caller makes sure that no other server said this.
#[must_use]
pub fn proves_missing_domain(answer: &str, domain: &str) -> bool {
    let text = answer.to_lowercase();
    let lookup = format!("mx lookup for {} failed", domain.to_lowercase());
    !domain.is_empty() && text.contains(NXDOMAIN) && text.contains(&lookup)
}
