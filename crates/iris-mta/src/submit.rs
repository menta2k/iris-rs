//! Hands messages to KumoMTA over SMTP (spec 010 D1). A message counts as
//! accepted only after the final reply, which KumoMTA sends once it is spooled.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::mime::header_of;
use async_trait::async_trait;
use iris_core::entity::Listener;
use iris_core::repo::OutboundRepository;
use iris_core::{DomainError, DomainResult, ErrorKind};
use lettre::message::Mailboxes;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{AsyncSmtpConnection, TlsParameters};
use lettre::transport::smtp::commands::{Data, Mail, Rcpt, Rset};
use lettre::transport::smtp::extension::{ClientId, Extension, MailBodyParameter, MailParameter};
use lettre::transport::smtp::Error as SmtpError;
use lettre::Address;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::{timeout, timeout_at, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// For a whole message, including waiting for a free connection.
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(60);
/// Shorter than the time after which KumoMTA closes an idle connection.
const KEEP_IDLE: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 64;
/// How long a listener is remembered, so that not every message reads the database.
const LISTENER_TTL: Duration = Duration::from_secs(10);

/// One message for one or more recipients.
#[derive(Clone)]
pub struct Submission {
    /// Envelope sender.
    pub sender: String,
    pub recipients: Vec<String>,
    /// Headers and body.
    pub message: String,
    /// Used if the listener requires authentication.
    pub credentials: Option<(String, String)>,
}

impl std::fmt::Debug for Submission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Submission")
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

/// A recipient the mail server refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub address: String,
    /// The reply, such as `550 5.1.1 no such user`.
    pub reason: String,
    pub permanent: bool,
}

/// The mail server's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Receipt {
    pub accepted: usize,
    pub rejected: Vec<Rejection>,
    pub simulated: bool,
    /// Some of the recipients that were not refused for good may have the message.
    pub uncertain: bool,
}

/// How far a handover got that ended without an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// No connection became free in time.
    Waiting,
    /// The mail server surely does not have the message.
    NotTaken,
    /// The mail server may have the message.
    Unknown,
}

#[derive(Debug, Clone)]
pub struct HandoverError {
    pub stage: Stage,
    pub error: DomainError,
}

/// Limits of one handover.
#[derive(Debug, Clone, Copy)]
pub struct Times {
    /// Give up waiting for a free connection.
    pub start_by: Instant,
    /// Give up waiting for the answer.
    pub finish_by: Instant,
}

/// Accepts messages for delivery.
#[async_trait]
pub trait Submitter: Send + Sync {
    /// # Errors
    /// Validation for a malformed address, dependency if there was no final answer.
    /// The message may still have been accepted if the connection broke at the end.
    async fn submit(&self, submission: &Submission) -> DomainResult<Receipt>;

    /// The same within these times, telling what a failure means for the message.
    async fn submit_within(
        &self,
        submission: &Submission,
        times: Times,
    ) -> Result<Receipt, HandoverError> {
        let done = timeout_at(times.finish_by, self.submit(submission)).await;
        done.unwrap_or_else(|_| Err(unavailable("no answer in time")))
            .map_err(|error| HandoverError {
                stage: match error.kind() {
                    ErrorKind::Validation => Stage::NotTaken,
                    _ => Stage::Unknown,
                },
                error,
            })
    }
}

/// Accepts everything and delivers nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct StubSubmitter;

#[async_trait]
impl Submitter for StubSubmitter {
    async fn submit(&self, submission: &Submission) -> DomainResult<Receipt> {
        let envelope = Envelope::new(submission)?;
        Ok(Receipt {
            accepted: envelope.recipients.len(),
            rejected: Vec::new(),
            simulated: true,
            uncertain: false,
        })
    }
}

/// How to reach the mail server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// Use STARTTLS. KumoMTA offers authentication only then.
    pub encrypt: bool,
    pub authenticate: bool,
    pub verify_certificate: bool,
}

/// Where submissions go.
#[derive(Clone)]
pub enum Destination {
    Fixed(Target),
    /// A submission listener of this node. The node name is unset outside a cluster.
    Listener {
        repo: Arc<dyn OutboundRepository>,
        node_id: Option<String>,
    },
}

impl std::fmt::Debug for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Fixed(t) => f.debug_tuple("Fixed").field(t).finish(),
            Self::Listener { node_id, .. } => f.debug_tuple("Listener").field(node_id).finish(),
        }
    }
}

/// The submission listener to use on `node_id`: its own before one for all nodes,
/// which it replaces if both use the same port. One that asks for a password comes
/// first, because allowed From domains only apply there; then the first by name.
#[must_use]
pub fn choose_listener(listeners: &[Listener], node_id: Option<&str>) -> Option<Target> {
    let own_ports: Vec<_> = listeners
        .iter()
        .filter(|l| l.enabled && node_id.is_some() && l.node_id.as_deref() == node_id)
        .map(|l| l.port)
        .collect();
    let chosen = listeners
        .iter()
        .filter(|l| l.enabled && l.kind == "submission")
        .filter(|l| node_id.is_none() || l.node_id.is_none() || l.node_id.as_deref() == node_id)
        .filter(|l| l.node_id.is_some() || !own_ports.contains(&l.port))
        .min_by_key(|l| {
            let shared = node_id.is_some() && l.node_id.is_none();
            (!l.require_auth, shared, l.name.as_str())
        })?;
    let host = match chosen.bind.trim_matches(['[', ']']) {
        "" | "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        bind => bind,
    };
    Some(Target {
        host: host.to_string(),
        port: u16::try_from(chosen.port).ok()?,
        encrypt: chosen.require_auth,
        authenticate: chosen.require_auth,
        // KumoMTA creates its own certificate unless one is configured.
        verify_certificate: false,
    })
}

/// The address in the `From` header, if there is one.
#[must_use]
pub fn sender_from_header(message: &str) -> Option<String> {
    let mailboxes: Mailboxes = header_of(message, "from")?.trim().parse().ok()?;
    let first = mailboxes.into_iter().next()?;
    Some(first.email.to_string())
}

struct Envelope {
    sender: Address,
    recipients: Vec<Address>,
    /// With CRLF line ends, which SMTP requires.
    message: String,
}

impl Envelope {
    fn new(s: &Submission) -> DomainResult<Self> {
        if s.recipients.is_empty() {
            return Err(DomainError::validation("at least one recipient is needed"));
        }
        Ok(Self {
            sender: crate::mime::address(&s.sender)?,
            recipients: s
                .recipients
                .iter()
                .map(|r| crate::mime::address(r))
                .collect::<DomainResult<_>>()?,
            message: s
                .message
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', "\r\n"),
        })
    }
}

enum Failure {
    /// The connection was already closed, so nothing was sent.
    Unused(SmtpError),
    Lost(SmtpError),
}

/// Connections belong to the credential they authenticated with.
#[derive(PartialEq, Eq, Hash)]
struct PoolKey {
    host: String,
    port: u16,
    credentials: Option<(String, String)>,
}

struct Idle {
    connection: AsyncSmtpConnection,
    since: Instant,
}

/// What one transaction achieved.
struct Sent {
    accepted: usize,
    rejected: Vec<Rejection>,
    /// The message was permanently refused for these recipients together.
    refused: Vec<Address>,
}

/// A message that is being handed over.
struct Delivery<'a> {
    key: PoolKey,
    connection: AsyncSmtpConnection,
    _permit: SemaphorePermit<'a>,
    receipt: Receipt,
    /// Groups of recipients to offer the message for again.
    retry: Vec<Vec<Address>>,
}

impl<'a> Delivery<'a> {
    fn new(
        key: PoolKey,
        connection: AsyncSmtpConnection,
        permit: SemaphorePermit<'a>,
        sent: Sent,
    ) -> Self {
        let mut delivery = Self {
            key,
            connection,
            _permit: permit,
            receipt: Receipt::default(),
            retry: Vec::new(),
        };
        delivery.add(sent);
        delivery
    }

    /// KumoMTA refuses a message for everybody if one recipient is suppressed, so
    /// halve the group until it is clear who that is.
    fn add(&mut self, sent: Sent) {
        self.receipt.accepted += sent.accepted;
        self.receipt.rejected.extend(sent.rejected);
        if let (first, second @ [_, ..]) = sent.refused.split_at(sent.refused.len() / 2) {
            self.retry.extend([second.to_vec(), first.to_vec()]);
        }
    }

    /// Some recipients may already have the message, so repeating all of it is wrong.
    fn interrupted(mut self, group: Vec<Address>, error: DomainError) -> DomainResult<Receipt> {
        if self.receipt.accepted == 0 {
            return Err(error);
        }
        let rest = std::iter::once(group).chain(self.retry).flatten();
        self.receipt.rejected.extend(rest.map(|a| Rejection {
            address: a.to_string(),
            reason: error.message.clone(),
            permanent: false,
        }));
        Ok(self.receipt)
    }
}

/// Submits over pooled SMTP connections.
pub struct SmtpSubmitter {
    destination: Destination,
    idle: Mutex<HashMap<PoolKey, Vec<Idle>>>,
    permits: Semaphore,
    listener: Mutex<Option<(Instant, Target)>>,
}

impl std::fmt::Debug for SmtpSubmitter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpSubmitter")
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Submitter for SmtpSubmitter {
    async fn submit(&self, submission: &Submission) -> DomainResult<Receipt> {
        let deadline = Instant::now() + SUBMIT_TIMEOUT;
        let times = Times {
            start_by: deadline,
            finish_by: deadline,
        };
        let done = self.submit_within(submission, times).await;
        done.map_err(|e| e.error)
    }

    async fn submit_within(
        &self,
        submission: &Submission,
        times: Times,
    ) -> Result<Receipt, HandoverError> {
        let stage = Mutex::new(Stage::Waiting);
        let done = self.hand_over(submission, times, &stage).await;
        done.map_err(|error| HandoverError {
            stage: *stage.lock().expect("stage lock"),
            error,
        })
    }
}

/// Where a handover is, so that an interruption at any point can be judged.
type Progress = Mutex<Stage>;

fn reached(progress: &Progress, stage: Stage) {
    *progress.lock().expect("stage lock") = stage;
}

impl SmtpSubmitter {
    async fn hand_over(
        &self,
        submission: &Submission,
        times: Times,
        progress: &Progress,
    ) -> DomainResult<Receipt> {
        let envelope =
            Envelope::new(submission).inspect_err(|_| reached(progress, Stage::NotTaken))?;
        let late = || unavailable("no answer in time");
        let reserved = timeout_at(times.start_by, self.reserve())
            .await
            .map_err(|_| late())?;
        reached(progress, Stage::NotTaken);
        let deadline = times.finish_by;
        let started = self.start(submission, &envelope, reserved?, progress);
        let mut delivery = timeout_at(deadline, started)
            .await
            .unwrap_or_else(|_| Err(late()))?;
        while let Some(group) = delivery.retry.pop() {
            reached(progress, Stage::NotTaken);
            let next = transaction(&mut delivery.connection, &envelope, &group, progress);
            match timeout_at(deadline, next).await {
                Ok(Ok(sent)) => delivery.add(sent),
                // The connection is not used again.
                failed => {
                    let reason = match failed {
                        Ok(Err(Failure::Unused(e) | Failure::Lost(e))) => unavailable(e),
                        _ => unavailable("no answer in time"),
                    };
                    delivery.receipt.uncertain =
                        *progress.lock().expect("stage lock") == Stage::Unknown;
                    return delivery.interrupted(group, reason);
                }
            }
        }
        self.keep(delivery.key, delivery.connection);
        Ok(delivery.receipt)
    }

    #[must_use]
    pub fn new(destination: Destination) -> Self {
        Self {
            destination,
            idle: Mutex::new(HashMap::new()),
            permits: Semaphore::new(MAX_CONNECTIONS),
            listener: Mutex::new(None),
        }
    }

    /// Wait for a free connection.
    async fn reserve(&self) -> DomainResult<(Target, SemaphorePermit<'_>)> {
        let target = self.target().await?;
        let permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| DomainError::internal("submission pool closed"))?;
        Ok((target, permit))
    }

    /// Offer the message for all recipients.
    async fn start<'a>(
        &'a self,
        s: &Submission,
        envelope: &Envelope,
        (target, permit): (Target, SemaphorePermit<'a>),
        progress: &Progress,
    ) -> DomainResult<Delivery<'a>> {
        let credentials = s.credentials.as_ref().filter(|_| target.authenticate);
        let key = PoolKey {
            host: target.host.clone(),
            port: target.port,
            credentials: credentials.cloned(),
        };

        let all = &envelope.recipients;
        while let Some(mut connection) = self.take_idle(&key) {
            match transaction(&mut connection, envelope, all, progress).await {
                Ok(sent) => return Ok(Delivery::new(key, connection, permit, sent)),
                Err(Failure::Unused(_)) => {}
                Err(Failure::Lost(e)) => return Err(unavailable(e)),
            }
        }
        let mut connection = connect(&target, credentials).await?;
        match transaction(&mut connection, envelope, all, progress).await {
            Ok(sent) => Ok(Delivery::new(key, connection, permit, sent)),
            Err(Failure::Unused(e) | Failure::Lost(e)) => Err(unavailable(e)),
        }
    }

    async fn target(&self) -> DomainResult<Target> {
        let (repo, node_id) = match &self.destination {
            Destination::Fixed(target) => return Ok(target.clone()),
            Destination::Listener { repo, node_id } => (repo, node_id.as_deref()),
        };
        let known = self.listener.lock().expect("listener lock").clone();
        if let Some((read_at, target)) = &known {
            if read_at.elapsed() < LISTENER_TTL {
                return Ok(target.clone());
            }
        }
        match repo.list_listeners().await {
            Ok(listeners) => {
                let target = choose_listener(&listeners, node_id).ok_or_else(|| {
                    DomainError::dependency(
                        "this node has no enabled submission listener to hand messages to",
                    )
                })?;
                *self.listener.lock().expect("listener lock") =
                    Some((Instant::now(), target.clone()));
                Ok(target)
            }
            // Injection keeps working while the database is down.
            Err(e) => known.map(|(_, target)| target).ok_or(e),
        }
    }

    fn take_idle(&self, key: &PoolKey) -> Option<AsyncSmtpConnection> {
        let mut idle = self.idle.lock().expect("pool lock");
        let connections = idle.get_mut(key)?;
        connections.retain(|c| c.since.elapsed() < KEEP_IDLE);
        connections.pop().map(|c| c.connection)
    }

    fn keep(&self, key: PoolKey, connection: AsyncSmtpConnection) {
        let mut idle = self.idle.lock().expect("pool lock");
        idle.retain(|_, connections| {
            connections.retain(|c| c.since.elapsed() < KEEP_IDLE);
            !connections.is_empty()
        });
        idle.entry(key).or_default().push(Idle {
            connection,
            since: Instant::now(),
        });
    }
}

fn unavailable(e: impl std::fmt::Display) -> DomainError {
    DomainError::dependency(format!("the mail server is unavailable: {e}"))
}

async fn connect(
    target: &Target,
    credentials: Option<&(String, String)>,
) -> DomainResult<AsyncSmtpConnection> {
    let hello = ClientId::default();
    let server = (target.host.as_str(), target.port);
    let mut connection = timeout(
        CONNECT_TIMEOUT,
        AsyncSmtpConnection::connect_tokio1(server, Some(CONNECT_TIMEOUT), &hello, None, None),
    )
    .await
    .map_err(|_| unavailable("connecting took too long"))?
    .map_err(unavailable)?;
    let offered = connection
        .server_info()
        .supports_feature(Extension::StartTls);
    if target.encrypt && target.verify_certificate && !offered {
        return Err(unavailable(
            "it offers no encryption, which is required unless injection.tls_insecure is set",
        ));
    }
    if target.encrypt && offered {
        let tls = TlsParameters::builder(target.host.clone())
            .dangerous_accept_invalid_certs(!target.verify_certificate)
            .dangerous_accept_invalid_hostnames(!target.verify_certificate)
            .build_rustls()
            .map_err(unavailable)?;
        connection
            .starttls(tls, &hello)
            .await
            .map_err(unavailable)?;
    }
    if let Some((user, password)) = credentials {
        let credentials = Credentials::new(user.clone(), password.clone());
        connection
            .auth(&[Mechanism::Plain], &credentials)
            .await
            .map_err(|e| {
                DomainError::dependency(format!(
                    "the mail server refused the credential; apply the configuration if it \
                     is new: {e}"
                ))
            })?;
    }
    Ok(connection)
}

/// The reply if the server refused something; the error if the connection is gone.
/// 421 announces that the server is closing it.
fn refusal(e: SmtpError) -> Result<(String, bool), SmtpError> {
    match e.status() {
        Some(code) if code.to_string() != "421" => {
            let text = std::error::Error::source(&e).map(ToString::to_string);
            let reason = format!("{code} {}", text.unwrap_or_default());
            Ok((reason.trim_end().to_string(), e.is_permanent()))
        }
        _ => Err(e),
    }
}

fn reject(addresses: &[Address], (reason, permanent): &(String, bool)) -> Vec<Rejection> {
    addresses
        .iter()
        .map(|a| Rejection {
            address: a.to_string(),
            reason: reason.clone(),
            permanent: *permanent,
        })
        .collect()
}

async fn transaction(
    connection: &mut AsyncSmtpConnection,
    envelope: &Envelope,
    recipients: &[Address],
    progress: &Progress,
) -> Result<Sent, Failure> {
    let eight_bit = connection
        .server_info()
        .supports_feature(Extension::EightBitMime)
        && !envelope.message.is_ascii();
    let parameters = if eight_bit {
        vec![MailParameter::Body(MailBodyParameter::EightBitMime)]
    } else {
        vec![]
    };
    let mut sent = Sent {
        accepted: 0,
        rejected: vec![],
        refused: vec![],
    };
    let mail = Mail::new(Some(envelope.sender.clone()), parameters);
    if let Err(e) = connection.command(mail).await {
        sent.rejected = reject(recipients, &refusal(e).map_err(Failure::Unused)?);
        return Ok(sent);
    }

    let mut accepted = Vec::new();
    for recipient in recipients {
        let rcpt = Rcpt::new(recipient.clone(), vec![]);
        match connection.command(rcpt).await {
            Ok(_) => accepted.push(recipient.clone()),
            Err(e) => {
                let refused = refusal(e).map_err(Failure::Lost)?;
                sent.rejected
                    .extend(reject(std::slice::from_ref(recipient), &refused));
            }
        }
    }
    if accepted.is_empty() {
        connection.command(Rset).await.map_err(Failure::Lost)?;
        return Ok(sent);
    }

    let stored = match connection.command(Data).await {
        Ok(_) => {
            reached(progress, Stage::Unknown);
            connection.message(envelope.message.as_bytes()).await
        }
        Err(e) => Err(e),
    };
    match stored {
        Ok(_) => sent.accepted = accepted.len(),
        Err(e) => {
            // Every reply but a good one means that the server does not have it.
            if e.status().is_some() {
                reached(progress, Stage::NotTaken);
            }
            let refused = refusal(e).map_err(Failure::Lost)?;
            if refused.1 && accepted.len() > 1 {
                sent.refused = accepted;
            } else {
                sent.rejected.extend(reject(&accepted, &refused));
            }
        }
    }
    Ok(sent)
}
