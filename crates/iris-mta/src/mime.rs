//! Builds messages from their parts (spec 035). Nothing in a part can add a header
//! or a recipient.

use iris_core::{DomainError, DomainResult};
use lettre::message::header::{
    ContentDisposition, ContentId, ContentTransferEncoding, ContentType, HeaderName, HeaderValue,
};
use lettre::message::{Body, Mailbox, Mailboxes, Message, MultiPart, SinglePart};
use lettre::Address;
use uuid::Uuid;

/// Routing rules may use either name: the one of the Go version, or GreenArrow's.
pub const MAILCLASS_HEADERS: [&str; 2] = ["X-Mail-Class", "X-GreenArrow-MailClass"];

/// Decided by the other parts of a message.
const RESERVED: [&str; 6] = ["from", "to", "cc", "bcc", "subject", "mime-version"];

/// The longest line that SMTP allows, without its end.
const MAX_LINE: usize = 998;

/// Such a word fits on a line together with the name of its header.
const MAX_WORD: usize = 900;

/// An address with an optional name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub email: String,
    pub name: Option<String>,
}

#[derive(Clone, Default)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub content: Vec<u8>,
    /// With or without angle brackets.
    pub content_id: Option<String>,
    /// Accept a content id without a domain.
    pub short_content_id: bool,
    /// Offered for saving, not shown inside the message.
    pub separate: bool,
}

/// What a message is made of.
#[derive(Clone, Default)]
pub struct Parts {
    pub from: Person,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub subject: String,
    pub text: Option<String>,
    pub html: Option<String>,
    pub amp_html: Option<String>,
    pub mailclass: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Of the generated `Message-ID`. Default: the domain of `from`.
    pub message_id_domain: Option<String>,
    pub attachments: Vec<Attachment>,
}

/// A message that is ready to submit.
#[derive(Clone)]
pub struct Built {
    pub message: String,
    pub message_id: Option<String>,
}

// The content of a message must not get into the log by accident.
macro_rules! opaque {
    ($($name:ident),*) => {$(
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )*};
}
opaque!(Attachment, Parts, Built);

fn invalid(text: impl Into<String>) -> DomainError {
    DomainError::validation(text)
}

fn one_line<'a>(what: &str, value: &'a str) -> DomainResult<&'a str> {
    if value.chars().any(char::is_control) {
        return Err(invalid(format!(
            "{what} contains a line break or another control character"
        )));
    }
    Ok(value)
}

/// Checks an email address.
///
/// # Errors
/// If it is malformed.
pub fn address(value: &str) -> DomainResult<Address> {
    let wrong = || invalid(format!("invalid email address {value:?}"));
    let given: Address = value.trim().parse().map_err(|_| wrong())?;
    // `"a"@b` is the same mailbox as `a@b`, so it must look the same, or the
    // suppression list would not know it.
    let bare = given.user().strip_prefix('"');
    match bare.and_then(|b| b.strip_suffix('"')) {
        Some(bare) if is_dot_atom(bare) => Address::new(bare, given.domain()).map_err(|_| wrong()),
        _ => Ok(given),
    }
}

fn mailbox(what: &str, person: &Person) -> DomainResult<Mailbox> {
    let name = person.name.as_deref().unwrap_or_default().trim();
    let name = one_line(what, name)?;
    let name = (!name.is_empty()).then(|| name.to_string());
    Ok(Mailbox::new(name, address(&person.email)?))
}

fn mailboxes(what: &str, people: &[Person]) -> DomainResult<Mailboxes> {
    people.iter().map(|p| mailbox(what, p)).collect()
}

/// The value with CRLF line ends. A line break is right only if the next line goes
/// on with text after a space.
fn folded(name: &str, value: &str) -> DomainResult<String> {
    let value = value.trim().replace("\r\n", "\n");
    let mut lines = value.split('\n');
    let first = lines.next().unwrap_or_default().to_string();
    let bad = |l: &str| l.chars().any(|c| c.is_control() && c != '\t');
    let mut out = first;
    if bad(&out) {
        return Err(invalid(format!(
            "header {name} contains a control character"
        )));
    }
    for line in lines {
        if !line.starts_with([' ', '\t']) || line.trim().is_empty() || bad(line) {
            return Err(invalid(format!(
                "header {name} contains a line break that does not fold it"
            )));
        }
        out.push_str("\r\n");
        out.push_str(line);
    }
    Ok(out)
}

fn header(name: &str, value: &str) -> DomainResult<HeaderValue> {
    let named = HeaderName::new_from_ascii(name.to_string())
        .map_err(|_| invalid(format!("invalid header name {name:?}")))?;
    let folded = folded(name, value)?;
    let fits =
        |(i, line): (usize, &str)| line.len() + if i == 0 { name.len() + 2 } else { 0 } <= MAX_LINE;
    if folded.is_ascii() && folded.split("\r\n").enumerate().all(fits) {
        let raw = folded.replace("\r\n", "");
        return Ok(HeaderValue::dangerous_new_pre_encoded(named, raw, folded));
    }
    let value = folded.replace("\r\n", "");
    if value
        .split([' ', '\t'])
        .any(|word| word.is_ascii() && word.len() > MAX_WORD)
    {
        return Err(invalid(format!(
            "header {name} has a part of more than {MAX_WORD} characters without a space"
        )));
    }
    Ok(HeaderValue::new(named, value))
}

/// The headers that the sender chose, with the mailclass in both of its headers.
fn chosen_headers(parts: &Parts) -> DomainResult<Vec<HeaderValue>> {
    let is_class = |name: &str| {
        MAILCLASS_HEADERS
            .iter()
            .any(|h| h.eq_ignore_ascii_case(name))
    };
    let mailclass = parts
        .mailclass
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    let given = |wanted: &str| {
        let mut found = parts.headers.iter().rev();
        let hit = found.find(|(n, _)| n.trim().eq_ignore_ascii_case(wanted));
        hit.map(|(_, v)| v.trim())
    };
    let mut all = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (name, value) in &parts.headers {
        let name = name.trim();
        let lower = name.to_ascii_lowercase();
        if value.trim().is_empty() && matches!(lower.as_str(), "message-id" | "date") {
            continue;
        }
        if RESERVED.contains(&lower.as_str()) || lower.starts_with("content-") {
            return Err(invalid(format!("header {name} cannot be set in headers")));
        }
        if !seen.insert(lower) {
            return Err(invalid(format!("header {name} is given twice")));
        }
        if !(mailclass.is_some() && is_class(name)) {
            all.push(header(name, value)?);
        }
    }
    let [ours, green] = MAILCLASS_HEADERS;
    if let Some(class) = mailclass {
        one_line("mailclass", class)?;
        all.push(header(ours, class)?);
        all.push(header(green, class)?);
    } else if let (None, Some(class)) = (given(ours), given(green)) {
        all.push(header(ours, class)?);
    }
    Ok(all)
}

fn is_dot_atom(s: &str) -> bool {
    let atext = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c);
    s.split('.').all(|a| !a.is_empty() && a.chars().all(atext))
}

fn content_id(attachment: &Attachment) -> DomainResult<Option<String>> {
    let Some(given) = attachment.content_id.as_deref() else {
        return Ok(None);
    };
    let bare = given.trim();
    let bare = bare
        .strip_prefix('<')
        .and_then(|b| b.strip_suffix('>'))
        .unwrap_or(bare);
    let valid = match bare.rsplit_once('@') {
        Some((local, domain)) => is_dot_atom(local) && is_dot_atom(domain),
        None => attachment.short_content_id && is_dot_atom(bare),
    };
    if valid {
        Ok(Some(format!("<{bare}>")))
    } else {
        Err(invalid(format!("invalid content_id {given:?}")))
    }
}

fn attachment_part(attachment: &Attachment) -> DomainResult<SinglePart> {
    let name = one_line("filename", attachment.filename.trim())?;
    if name.is_empty() {
        return Err(invalid("an attachment needs a filename"));
    }
    let kind = one_line("content_type", attachment.content_type.trim())?;
    let kind =
        ContentType::parse(kind).map_err(|_| invalid(format!("invalid content_type {kind:?}")))?;
    let disposition = if attachment.separate {
        ContentDisposition::attachment(name)
    } else {
        ContentDisposition::inline_with_name(name)
    };
    let mut part = SinglePart::builder().header(kind).header(disposition);
    if let Some(id) = content_id(attachment)? {
        part = part.header(ContentId::from(id));
    }
    let content = attachment.content.clone();
    let body = Body::new_with_encoding(content, ContentTransferEncoding::Base64)
        .map_err(|_| DomainError::internal("attachment cannot be encoded"))?;
    Ok(part.body(body))
}

enum Content {
    Single(SinglePart),
    Multi(MultiPart),
}

impl Content {
    fn within(self, outer: lettre::message::MultiPartBuilder) -> MultiPart {
        match self {
            Self::Single(part) => outer.singlepart(part),
            Self::Multi(part) => outer.multipart(part),
        }
    }
}

/// The versions of the text, the one to prefer last. AMP comes before HTML, as
/// mail programs expect.
fn versions(parts: &Parts) -> DomainResult<Content> {
    let filled = |s: &Option<String>| s.clone().filter(|s| !s.trim().is_empty());
    let (text, html) = (filled(&parts.text), filled(&parts.html));
    if text.is_none() && html.is_none() {
        return Err(invalid("html or text is required"));
    }
    let amp = match filled(&parts.amp_html) {
        Some(amp) => {
            let kind = ContentType::parse("text/x-amp-html; charset=utf-8")
                .map_err(|_| DomainError::internal("AMP type"))?;
            Some(SinglePart::builder().header(kind).body(amp))
        }
        None => None,
    };
    let all = [text.map(SinglePart::plain), amp, html.map(SinglePart::html)];
    let mut all = all.into_iter().flatten();
    let first = all
        .next()
        .ok_or_else(|| DomainError::internal("no content"))?;
    let rest: Vec<_> = all.collect();
    if rest.is_empty() {
        return Ok(Content::Single(first));
    }
    let start = MultiPart::alternative().singlepart(first);
    Ok(Content::Multi(
        rest.into_iter().fold(start, MultiPart::singlepart),
    ))
}

/// Pictures that the HTML shows belong to it; all other files follow.
fn content(parts: &Parts) -> DomainResult<Content> {
    let mut content = versions(parts)?;
    let shown = |a: &&Attachment| a.content_id.is_some() && !a.separate;
    let (pictures, files): (Vec<_>, Vec<_>) = parts.attachments.iter().partition(shown);
    for (group, outer) in [
        (pictures, MultiPart::related()),
        (files, MultiPart::mixed()),
    ] {
        if group.is_empty() {
            continue;
        }
        let mut multi = content.within(outer);
        for attachment in group {
            multi = multi.singlepart(attachment_part(attachment)?);
        }
        content = Content::Multi(multi);
    }
    Ok(content)
}

/// The message with its headers. `Date` and `Message-ID` are added if they are
/// missing.
///
/// # Errors
/// Validation if a part is missing or malformed.
pub fn build(parts: &Parts) -> DomainResult<Built> {
    let from = mailbox("from_name", &parts.from)?;
    let subject = parts.subject.trim().replace('\t', " ");
    let subject = one_line("subject", &subject)?;
    if subject.is_empty() {
        return Err(invalid("subject is required"));
    }
    if parts.to.is_empty() {
        return Err(invalid("to is required"));
    }
    let given = parts.headers.iter().rev();
    let given = given
        .filter(|(n, _)| n.trim().eq_ignore_ascii_case("message-id"))
        .map(|(_, v)| v.trim().to_string())
        .find(|v| !v.is_empty());
    let mut builder = Message::builder()
        .from(from.clone())
        .mailbox(lettre::message::header::To::from(mailboxes(
            "to", &parts.to,
        )?))
        .subject(subject);
    if !parts.cc.is_empty() {
        builder = builder.mailbox(lettre::message::header::Cc::from(mailboxes(
            "cc", &parts.cc,
        )?));
    }
    let message_id = if let Some(id) = given {
        id
    } else {
        let domain = match parts.message_id_domain.as_deref().map(str::trim) {
            Some(d) if !d.is_empty() => address(&format!("iris@{d}"))
                .map_err(|_| invalid(format!("invalid message_id_domain {d:?}")))?
                .domain()
                .to_string(),
            _ => from.email.domain().to_string(),
        };
        let id = format!("{}@{domain}", Uuid::new_v4().simple());
        builder = builder.message_id(Some(format!("<{id}>")));
        id
    };
    for value in chosen_headers(parts)? {
        builder = builder.raw_header(value);
    }
    let message = match content(parts)? {
        Content::Single(part) => builder.singlepart(part),
        Content::Multi(part) => builder.multipart(part),
    }
    .map_err(|e| DomainError::internal(format!("message: {e}")))?;
    let message =
        String::from_utf8(message.formatted()).map_err(|_| DomainError::internal("not text"))?;
    Ok(Built {
        message,
        message_id: Some(message_id),
    })
}

/// The first header of that name, unfolded.
#[must_use]
pub fn header_of(message: &str, name: &str) -> Option<String> {
    let mut value: Option<String> = None;
    for line in message.lines() {
        if line.is_empty() {
            break;
        }
        match &mut value {
            Some(v) if line.starts_with([' ', '\t']) => v.push_str(line),
            Some(_) => break,
            None => {
                value = line
                    .split_once(':')
                    .filter(|(n, _)| n.trim_end().eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.trim_start().to_string());
            }
        }
    }
    value
}

fn count_from(message: &str) -> usize {
    let head = message.lines().take_while(|l| !l.is_empty());
    let names = head.filter_map(|l| l.split_once(':'));
    names
        .filter(|(n, _)| n.trim_end().eq_ignore_ascii_case("from"))
        .count()
}

/// A complete message of the sender. Only the mailclass is written into it.
///
/// # Errors
/// Validation if it is empty or the mailclass is malformed.
pub fn complete(message: &str, mailclass: Option<&str>) -> DomainResult<Built> {
    if message.trim().is_empty() {
        return Err(invalid("mime must not be empty"));
    }
    let mut message = message.replace("\r\n", "\n");
    if !message.ends_with('\n') {
        message.push('\n');
    }
    // Which of them counts would be up to the reader.
    if count_from(&message) > 1 {
        return Err(invalid("mime has more than one From header"));
    }
    let [ours, green] = MAILCLASS_HEADERS;
    let mailclass = mailclass.map(str::trim).filter(|m| !m.is_empty());
    let added = if let Some(class) = mailclass {
        one_line("mailclass", class)?;
        message = without(&message, &MAILCLASS_HEADERS);
        vec![(ours, class.to_string()), (green, class.to_string())]
    } else if header_of(&message, ours).is_none() {
        let class = header_of(&message, green);
        class.map(|c| (ours, c)).into_iter().collect()
    } else {
        vec![]
    };
    let added: String = added
        .iter()
        .map(|(name, value)| format!("{name}: {value}\n"))
        .collect();
    let message_id = header_of(&message, "Message-ID").and_then(|id| {
        let (_, rest) = id.split_once('<')?;
        rest.split_once('>').map(|(id, _)| id.to_string())
    });
    Ok(Built {
        message: format!("{added}{message}"),
        message_id,
    })
}

/// The message without these headers.
fn without(message: &str, names: &[&str]) -> String {
    let mut out = String::with_capacity(message.len());
    let (mut in_headers, mut dropping) = (true, false);
    for line in message.split_inclusive('\n') {
        if in_headers {
            if line == "\n" {
                in_headers = false;
                dropping = false;
            } else if !line.starts_with([' ', '\t']) {
                let name = line.split_once(':').map_or("", |(n, _)| n.trim_end());
                dropping = names.iter().any(|n| n.eq_ignore_ascii_case(name));
            }
        }
        if !dropping {
            out.push_str(line);
        }
    }
    out
}
