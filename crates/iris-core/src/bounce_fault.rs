//! Whose fault is a rejection? (spec 009 FR-018, research D11). Only the
//! recipient's own fault justifies suppressing them at once: a blocklisted
//! sending IP would otherwise suppress every valid address it was refused for.

/// The cause of a final delivery failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BounceFault {
    /// The address or its domain does not exist, or is disabled.
    Recipient,
    /// The receiver objected to the sending IP, domain or content.
    Sender,
    /// Anything else, such as a full mailbox.
    Unclear,
}

/// Enhanced status codes as (class, subject, detail).
type Code = (u8, u16, u16);

/// `x.1.1`-style codes that say the recipient is bad.
const RECIPIENT_CODES: [(u16, u16); 6] = [(1, 1), (1, 2), (1, 3), (1, 6), (1, 10), (2, 1)];
/// Sender-address codes; every `x.7.y` policy code counts as well.
const SENDER_CODES: [(u16, u16); 2] = [(1, 7), (1, 8)];
/// Codes that say nothing by themselves, so the wording decides.
const GENERIC_CODES: [(u16, u16); 3] = [(0, 0), (5, 0), (4, 4)];

const RECIPIENT_PHRASES: &[&str] = &[
    "user unknown",
    "unknown user",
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
    "mailbox is disabled",
    "mailbox not found",
    "account is disabled",
    "account has been disabled",
    "host or domain name not found",
    "domain not found",
    "nxdomain",
];
const SENDER_PHRASES: &[&str] = &[
    "spam",
    "blocklist",
    "block list",
    "blacklist",
    "blocked",
    "dnsbl",
    "banned",
    "reputation",
    "unsolicited",
    "unauthenticated",
    "greylist",
    "dmarc",
    "sender address",
    "sender domain",
    "sender rejected",
    "sender verif",
    "reverse dns",
    "rdns",
    "ptr record",
    "helo",
    "ehlo",
];

/// Decide from the server's response, or from [`dsn_failure_text`] for a bounce
/// message. A specific status code decides first, then known wording; when the
/// wording points both ways the answer is [`BounceFault::Unclear`].
#[must_use]
pub fn bounce_fault(text: &str) -> BounceFault {
    let wording = without_addresses(&text.to_ascii_lowercase());
    let blames = |phrases: &[&str]| phrases.iter().any(|p| wording.contains(p));
    let (recipient, sender) = (blames(RECIPIENT_PHRASES), blames(SENDER_PHRASES));

    match specific_code(text) {
        Some((_, subject, detail)) if subject == 7 || SENDER_CODES.contains(&(subject, detail)) => {
            BounceFault::Sender
        }
        Some(_) if sender => BounceFault::Sender,
        Some((5, subject, detail)) if RECIPIENT_CODES.contains(&(subject, detail)) => {
            BounceFault::Recipient
        }
        Some(_) => BounceFault::Unclear,
        None => match (recipient, sender) {
            (true, false) => BounceFault::Recipient,
            (false, true) => BounceFault::Sender,
            _ => BounceFault::Unclear,
        },
    }
}

/// The first status code that is not generic.
fn specific_code(text: &str) -> Option<Code> {
    status_codes(text).find(|(_, subject, detail)| !GENERIC_CODES.contains(&(*subject, *detail)))
}

/// All status codes in the text.
pub(crate) fn status_codes(text: &str) -> impl Iterator<Item = Code> + '_ {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .filter_map(parse_code)
}

/// Parse `5.1.1`, optionally followed by a full stop. IP addresses have a
/// fourth part and are not codes.
fn parse_code(token: &str) -> Option<Code> {
    let mut parts = token.trim_matches('.').split('.');
    let class: u8 = parts.next()?.parse().ok()?;
    let subject: u16 = parts.next()?.parse().ok()?;
    let detail: u16 = parts.next()?.parse().ok()?;
    let valid = matches!(class, 4 | 5) && subject <= 7 && detail <= 999 && parts.next().is_none();
    valid.then_some((class, subject, detail))
}

/// Drop email addresses: `spam@example.com` is a recipient, not a reason.
pub(crate) fn without_addresses(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !word.contains('@'))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The `Status` and `Diagnostic-Code` fields of the first failed recipient in a
/// bounce message. The rest of the message is ignored: it quotes the original
/// mail and free text, which may mention any code. Empty if there are none.
#[must_use]
pub fn dsn_failure_text(raw: &str) -> String {
    ["status:", "diagnostic-code:"]
        .into_iter()
        .filter_map(|name| header_value(raw, name))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a bounce message reports a final failure. Return addresses also
/// receive delay notices, delivery receipts and auto-replies.
#[must_use]
pub fn dsn_is_final_failure(raw: &str) -> bool {
    match header_value(raw, "action:") {
        Some(action) => action.eq_ignore_ascii_case("failed"),
        None => header_value(raw, "status:").is_some_and(|s| s.starts_with('5')),
    }
}

/// Longest header value that is looked at. The sender of a bounce message is not
/// trusted, and real values are far shorter.
const MAX_HEADER_BYTES: usize = 4_096;

/// The first header called `name` (lowercase, with colon), folded lines joined.
fn header_value(raw: &str, name: &str) -> Option<String> {
    let mut lines = raw.lines().skip_while(|l| {
        !l.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
    });
    let mut value = lines.next()?.get(name.len()..)?.trim().to_string();
    for line in lines.take_while(|l| l.starts_with([' ', '\t']) && !l.trim().is_empty()) {
        if value.len() >= MAX_HEADER_BYTES {
            break;
        }
        value.push(' ');
        value.push_str(line.trim());
    }
    let end = value
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .take_while(|&end| end <= MAX_HEADER_BYTES)
        .last()
        .unwrap_or(0);
    value.truncate(end);
    Some(value)
}
