//! Builds the plain text messages that Iris itself sends.

use iris_core::{DomainError, DomainResult};
use lettre::message::header::ContentType;
use lettre::message::Mailbox;
use lettre::{Address, Message};

/// A plain text message.
#[derive(Debug, Clone, Copy)]
pub struct TextMessage<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub subject: &'a str,
    /// The part of the message id before the `@`.
    pub id: &'a str,
    pub body: &'a str,
}

/// The message with its headers, ready to submit.
///
/// # Errors
/// If an address is malformed.
pub fn text_message(m: &TextMessage<'_>) -> DomainResult<String> {
    let address = |a: &str| {
        a.parse::<Address>()
            .map_err(|_| DomainError::validation(format!("invalid email address {a:?}")))
    };
    let from = address(m.from)?;
    let message = Message::builder()
        .message_id(Some(format!("<{}@{}>", m.id, from.domain())))
        .from(Mailbox::new(None, from))
        .to(Mailbox::new(None, address(m.to)?))
        .subject(m.subject)
        .header(ContentType::TEXT_PLAIN)
        .body(m.body.to_string())
        .map_err(|e| DomainError::internal(format!("message: {e}")))?;
    String::from_utf8(message.formatted()).map_err(|_| DomainError::internal("message is not text"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_cannot_be_injected() {
        let message = text_message(&TextMessage {
            from: "probe@example.com",
            to: "seed@example.net",
            subject: "hi\r\nBcc: victim@example.org",
            id: "iris-1",
            body: "text",
        })
        .unwrap();
        assert!(!message.contains("\r\nBcc:"), "{message}");
        assert!(message.contains("Message-ID: <iris-1@example.com>"));
        assert!(message.contains("Date: "));
    }
}
