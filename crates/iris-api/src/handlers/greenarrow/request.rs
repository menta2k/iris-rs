//! The fields of a request, and what is wrong with them.

use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD_NO_PAD};
use iris_core::{DomainError, DomainResult};
use iris_mta::mime::{address, build, complete, Attachment, Built, Parts, Person};
use iris_mta::sender_from_header;
use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::reply::RequestError;

const MAX_MESSAGES: usize = 500;
const DEFAULT_TIME: u64 = 31;
const MAX_TIME: u64 = 60;
/// Far more than a client needs. Without limits, one request could keep Iris busy
/// for hours.
const MAX_HEADERS: usize = 100;
const MAX_ATTACHMENTS: usize = 100;

/// The outermost fields. What they contain is parsed only after the login.
#[derive(Deserialize)]
pub struct Envelope<'a> {
    #[serde(borrow)]
    username: Option<&'a RawValue>,
    #[serde(borrow)]
    password: Option<&'a RawValue>,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    #[serde(borrow)]
    messages: Option<&'a RawValue>,
    #[serde(borrow)]
    max_request_time: Option<&'a RawValue>,
    #[serde(borrow)]
    injection_method: Option<&'a RawValue>,
}

/// What to send, and how long it may take.
pub struct Order<'a> {
    pub messages: Vec<&'a RawValue>,
    pub single: bool,
    pub time: Duration,
}

impl<'a> Envelope<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, RequestError> {
        let first = bytes.iter().find(|b| !b.is_ascii_whitespace());
        if first != Some(&b'{') && serde_json::from_slice::<IgnoredAny>(bytes).is_ok() {
            return Err(RequestError::new("request must be a JSON object"));
        }
        serde_json::from_slice(bytes).map_err(|_| RequestError::new("unable to decode json"))
    }

    pub fn login(&self) -> Result<(String, String), RequestError> {
        let text = |name: &str, raw: Option<&RawValue>| {
            let raw = raw.ok_or_else(|| RequestError::new(format!("need key '{name}'")))?;
            serde_json::from_str(raw.get())
                .map_err(|_| RequestError::new(format!("'{name}' must be a string")))
        };
        Ok((
            text("username", self.username)?,
            text("password", self.password)?,
        ))
    }

    pub fn order(&self) -> Result<Order<'a>, RequestError> {
        let method = self.injection_method.map(RawValue::get);
        if !matches!(method, None | Some("\"redis\"" | "\"qmqp\"")) {
            return Err(RequestError::new("injection_method must be redis or qmqp"));
        }
        let seconds = match self.max_request_time {
            None => DEFAULT_TIME,
            Some(raw) => serde_json::from_str(raw.get())
                .ok()
                .filter(|s| (1..=MAX_TIME).contains(s))
                .ok_or_else(|| {
                    RequestError::new("max_request_time must be an integer between 1 and 60")
                })?,
        };
        let time = Duration::from_secs(seconds);
        match (self.message, self.messages) {
            (Some(message), None) => Ok(Order {
                messages: vec![message],
                single: true,
                time,
            }),
            (None, Some(raw)) => {
                let messages: Vec<&RawValue> = serde_json::from_str(raw.get())
                    .map_err(|_| RequestError::new("'messages' must be an array"))?;
                if messages.is_empty() || messages.len() > MAX_MESSAGES {
                    return Err(RequestError::new(format!(
                        "'messages' must have 1 to {MAX_MESSAGES} messages"
                    )));
                }
                Ok(Order {
                    messages,
                    single: false,
                    time,
                })
            }
            (None, None) => Err(RequestError::new("need key 'message' or 'messages'")),
            (Some(_), Some(_)) => Err(RequestError::new(
                "only one of 'message' and 'messages' may be given",
            )),
        }
    }
}

#[derive(Deserialize)]
struct Recipient {
    email: Option<String>,
    name: Option<String>,
    // Only for individualized messages.
    variables: Option<IgnoredAny>,
    message_id: Option<IgnoredAny>,
    click_tracking_id: Option<IgnoredAny>,
    headers: Option<IgnoredAny>,
}

/// GreenArrow takes an object, the Go version took a list of objects.
#[derive(Deserialize)]
#[serde(untagged)]
enum Headers {
    One(Map<String, Value>),
    Many(Vec<Map<String, Value>>),
}

#[derive(Deserialize)]
struct AttachmentFields {
    filename: Option<String>,
    content_type: Option<String>,
    content: Option<String>,
    content_base64: Option<String>,
    content_id: Option<String>,
    content_disposition: Option<String>,
    allow_content_id_as_localpart_only: Option<bool>,
}

#[derive(Deserialize)]
struct Fields {
    individualize_messages: Option<bool>,
    message_variables: Option<IgnoredAny>,
    mime: Option<String>,
    html: Option<String>,
    text: Option<String>,
    amp_html: Option<String>,
    subject: Option<String>,
    envelope_recipients: Option<Vec<String>>,
    to: Option<Vec<Recipient>>,
    cc: Option<Vec<Recipient>>,
    bcc: Option<Vec<String>>,
    from_email: Option<String>,
    from_name: Option<String>,
    return_path: Option<String>,
    mailclass: Option<String>,
    route: Option<IgnoredAny>,
    message_id_domain: Option<String>,
    received_header: Option<String>,
    headers: Option<Headers>,
    idempotence_key: Option<String>,
    attachments: Option<Vec<AttachmentFields>>,
}

/// A message that can be handed over.
pub struct Prepared {
    pub sender: String,
    pub recipients: Vec<String>,
    pub built: Built,
    pub key: Option<String>,
}

fn invalid(text: impl Into<String>) -> DomainError {
    DomainError::validation(text)
}

fn filled(value: Option<&String>) -> Option<&str> {
    value.map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// The identifier that the client wants back.
pub fn id_of(raw: &RawValue) -> Option<Value> {
    #[derive(Deserialize)]
    struct OnlyId {
        id: Option<Value>,
    }
    let id = serde_json::from_str::<OnlyId>(raw.get()).ok()?.id?;
    (id.is_string() || id.is_number()).then_some(id)
}

pub fn prepare(raw: &RawValue, max_recipients: usize) -> DomainResult<Prepared> {
    if !raw.get().starts_with('{') {
        return Err(invalid("a message must be a JSON object"));
    }
    let fields: Fields =
        serde_json::from_str(raw.get()).map_err(|e| invalid(format!("invalid message: {e}")))?;
    check_supported(&fields)?;
    check_sizes(&fields, max_recipients)?;
    let key = fields.idempotence_key.clone();
    if key.as_ref().is_some_and(String::is_empty) {
        return Err(invalid("idempotence_key must not be empty"));
    }
    let return_path = filled(fields.return_path.as_ref()).map(ToString::to_string);
    let (built, default_sender, recipients) = match fields.mime.clone() {
        Some(mime) => from_mime(&fields, &mime)?,
        None => from_fields(fields)?,
    };
    // Without a sender, bounces would be lost and the allowed From domains ignored.
    let sender = return_path.or(default_sender).ok_or_else(|| {
        invalid("return_path is required if mime has no From header with a readable address")
    })?;
    if recipients.is_empty() {
        return Err(invalid("at least one recipient is required"));
    }
    if recipients.len() > max_recipients {
        return Err(invalid(format!(
            "too many recipients (max {max_recipients})"
        )));
    }
    Ok(Prepared {
        sender: address(&sender)?.to_string(),
        recipients: distinct(&recipients)?,
        built,
        key,
    })
}

fn check_sizes(fields: &Fields, max_recipients: usize) -> DomainResult<()> {
    let count = |l: &Option<Vec<Recipient>>| l.as_ref().map_or(0, Vec::len);
    let shown = count(&fields.to) + count(&fields.cc);
    if shown > max_recipients {
        return Err(invalid(format!(
            "too many recipients in to and cc (max {max_recipients})"
        )));
    }
    let headers = match &fields.headers {
        None => 0,
        Some(Headers::One(map)) => map.len(),
        Some(Headers::Many(maps)) => maps.iter().map(Map::len).sum(),
    };
    if headers > MAX_HEADERS {
        return Err(invalid(format!("too many headers (max {MAX_HEADERS})")));
    }
    if fields.attachments.as_ref().map_or(0, Vec::len) > MAX_ATTACHMENTS {
        return Err(invalid(format!(
            "too many attachments (max {MAX_ATTACHMENTS})"
        )));
    }
    Ok(())
}

fn distinct(recipients: &[String]) -> DomainResult<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut all = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let recipient = address(recipient)?.to_string();
        if seen.insert(recipient.clone()) {
            all.push(recipient);
        }
    }
    Ok(all)
}

fn check_supported(fields: &Fields) -> DomainResult<()> {
    if fields.individualize_messages == Some(true) {
        return Err(invalid("individualize_messages is not supported"));
    }
    if fields.route.is_some() {
        return Err(invalid("route is not supported; use mailclass"));
    }
    let people = fields.to.iter().chain(&fields.cc).flatten();
    let individual = |r: &Recipient| {
        r.variables.is_some()
            || r.message_id.is_some()
            || r.click_tracking_id.is_some()
            || r.headers.is_some()
    };
    if fields.message_variables.is_some() || people.into_iter().any(individual) {
        return Err(invalid(
            "message_variables, and variables, message_id, click_tracking_id and headers of a \
             recipient need individualize_messages, which is not supported",
        ));
    }
    match fields.received_header.as_deref() {
        None | Some("none" | "show_source" | "hide_source") => Ok(()),
        Some(_) => Err(invalid(
            "received_header must be none, show_source or hide_source",
        )),
    }
}

type Assembled = (Built, Option<String>, Vec<String>);

fn from_mime(fields: &Fields, mime: &str) -> DomainResult<Assembled> {
    let given = [
        ("html", fields.html.is_some()),
        ("text", fields.text.is_some()),
        ("amp_html", fields.amp_html.is_some()),
        ("subject", fields.subject.is_some()),
        ("to", fields.to.is_some()),
        ("cc", fields.cc.is_some()),
        ("bcc", fields.bcc.is_some()),
        ("from_email", fields.from_email.is_some()),
        ("from_name", fields.from_name.is_some()),
        ("attachments", fields.attachments.is_some()),
        ("message_id_domain", fields.message_id_domain.is_some()),
        ("headers", fields.headers.is_some()),
    ];
    if let Some((name, _)) = given.iter().find(|(_, given)| *given) {
        return Err(invalid(format!("{name} is not allowed together with mime")));
    }
    let recipients = fields.envelope_recipients.clone();
    let recipients =
        recipients.ok_or_else(|| invalid("envelope_recipients is required with mime"))?;
    let built = complete(mime, fields.mailclass.as_deref())?;
    Ok((built, sender_from_header(mime), recipients))
}

fn people(what: &str, list: Option<Vec<Recipient>>) -> DomainResult<Vec<Person>> {
    list.unwrap_or_default()
        .into_iter()
        .map(|r| {
            let email = r.email.filter(|e| !e.trim().is_empty());
            let email = email.ok_or_else(|| invalid(format!("email is required in {what}")))?;
            Ok(Person {
                email,
                name: r.name,
            })
        })
        .collect()
}

fn from_fields(fields: Fields) -> DomainResult<Assembled> {
    let from_email = filled(fields.from_email.as_ref())
        .ok_or_else(|| invalid("from_email is required"))?
        .to_string();
    let to = people("to", fields.to)?;
    let cc = people("cc", fields.cc)?;
    let recipients = fields.envelope_recipients.unwrap_or_else(|| {
        let shown = to.iter().chain(&cc).map(|p| p.email.clone());
        shown.chain(fields.bcc.unwrap_or_default()).collect()
    });
    let attachments = fields.attachments.unwrap_or_default();
    let parts = Parts {
        from: Person {
            email: from_email.clone(),
            name: fields.from_name,
        },
        to,
        cc,
        subject: fields.subject.unwrap_or_default(),
        text: fields.text,
        html: fields.html,
        amp_html: fields.amp_html,
        mailclass: fields.mailclass,
        headers: headers(fields.headers)?,
        message_id_domain: fields.message_id_domain,
        attachments: attachments
            .into_iter()
            .map(attachment)
            .collect::<DomainResult<_>>()?,
    };
    Ok((build(&parts)?, Some(from_email), recipients))
}

fn headers(headers: Option<Headers>) -> DomainResult<Vec<(String, String)>> {
    let maps = match headers {
        None => vec![],
        Some(Headers::One(map)) => vec![map],
        Some(Headers::Many(maps)) => maps,
    };
    maps.into_iter()
        .flatten()
        .map(|(name, value)| match value {
            Value::String(text) => Ok((name, text)),
            Value::Number(n) => Ok((name, n.to_string())),
            _ => Err(invalid(format!("header {name:?} must be a string"))),
        })
        .collect()
}

fn attachment(a: AttachmentFields) -> DomainResult<Attachment> {
    let content = match (a.content, a.content_base64) {
        (Some(raw), None) => raw.into_bytes(),
        (None, Some(mut encoded)) => {
            encoded.retain(|c| !c.is_ascii_whitespace());
            BASE64_STANDARD_NO_PAD
                .decode(encoded.trim_end_matches('='))
                .map_err(|_| invalid("content_base64 of an attachment is not base64"))?
        }
        _ => {
            return Err(invalid(
                "an attachment needs exactly one of content and content_base64",
            ))
        }
    };
    let separate = match a.content_disposition.as_deref() {
        None | Some("inline") => false,
        Some("attachment") => true,
        Some(_) => return Err(invalid("content_disposition must be inline or attachment")),
    };
    Ok(Attachment {
        filename: a.filename.unwrap_or_default(),
        content_type: a.content_type.unwrap_or_default(),
        content,
        content_id: a.content_id,
        short_content_id: a.allow_content_id_as_localpart_only == Some(true),
        separate,
    })
}
