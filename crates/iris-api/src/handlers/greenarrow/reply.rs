//! Answers in GreenArrow's format.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use iris_core::{DomainError, ErrorKind};
use iris_mta::Rejection;
use serde_json::{json, Map, Value};

/// Whose HTTP statuses to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// Always 200.
    GreenArrow,
    GoVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    Success,
    Duplicate,
    DuplicateInProgress,
    Validation,
    Request,
    Login,
    Internal,
    TooLate,
    SkippedAfterError,
    SkippedTooLate,
}

impl Reason {
    fn name(self) -> &'static str {
        match self {
            Self::Success => "success_immediate",
            Self::Duplicate => "duplicate",
            Self::DuplicateInProgress => "duplicate_in_progress",
            Self::Validation => "message_validation_error",
            Self::Request | Self::Login => "request_error",
            Self::Internal => "internal_error",
            Self::TooLate => "aborted_after_throttled",
            Self::SkippedAfterError => "skipped_batch_internal_error",
            Self::SkippedTooLate => "skipped_batch_timeout",
        }
    }

    fn status(self, dialect: Dialect) -> StatusCode {
        match (dialect, self) {
            (Dialect::GreenArrow, _) | (_, Self::Success | Self::Duplicate) => StatusCode::OK,
            (_, Self::Validation | Self::Request) => StatusCode::BAD_REQUEST,
            (_, Self::Login) => StatusCode::UNAUTHORIZED,
            (_, Self::Internal | Self::TooLate) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// The request as a whole failed.
#[derive(Debug)]
pub struct RequestError {
    pub text: String,
    reason: Reason,
}

impl RequestError {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            reason: Reason::Request,
        }
    }

    pub fn internal(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            reason: Reason::Internal,
        }
    }
}

impl From<DomainError> for RequestError {
    fn from(e: DomainError) -> Self {
        if e.kind() == ErrorKind::Unauthenticated {
            return Self {
                text: "incorrect username/password".into(),
                reason: Reason::Login,
            };
        }
        tracing::error!("injection failed: {e}");
        Self::internal("internal error")
    }
}

/// What became of one message.
#[derive(Debug)]
pub struct Answer {
    pub id: Option<Value>,
    pub reason: Reason,
    /// Empty on success.
    pub error: String,
    pub message_id: Option<String>,
    /// An idempotence key was given.
    pub keyed: bool,
    pub rejected: Vec<Rejection>,
    pub simulated: bool,
}

impl Answer {
    pub fn new(reason: Reason, error: impl Into<String>) -> Self {
        Self {
            id: None,
            reason,
            error: error.into(),
            message_id: None,
            keyed: false,
            rejected: vec![],
            simulated: false,
        }
    }

    pub fn is_success(&self) -> bool {
        matches!(self.reason, Reason::Success | Reason::Duplicate)
    }

    fn fields(self, single: bool) -> Map<String, Value> {
        let mut out = Map::new();
        let mut add = |name: &str, value: Value| out.insert(name.into(), value);
        add("success", u8::from(self.is_success()).into());
        add("result_reason", self.reason.name().into());
        if self.is_success() {
            let again = self.reason == Reason::Duplicate;
            if again {
                add("message_id", Value::Null);
            } else if let Some(id) = self.message_id {
                add("message_id", id.into());
            }
            if self.keyed {
                add("duplicate", u8::from(again).into());
            }
        } else {
            add("error", self.error.into());
        }
        if !single {
            let skipped = [Reason::SkippedAfterError, Reason::SkippedTooLate];
            let attempted = !skipped.contains(&self.reason);
            add("attempted", u8::from(attempted).into());
        }
        if let Some(id) = self.id {
            add("id", id);
        }
        if !self.rejected.is_empty() {
            let rejected = self.rejected.iter();
            let rejected = rejected.map(|r| json!({ "address": r.address, "reason": r.reason }));
            add("rejected", rejected.collect());
        }
        if self.simulated {
            add("simulated", true.into());
        }
        out
    }
}

/// How often each reason occurs, for the log.
pub fn reasons(answers: &[Answer]) -> BTreeMap<&'static str, usize> {
    answers.iter().fold(BTreeMap::new(), |mut all, a| {
        *all.entry(a.reason.name()).or_default() += 1;
        all
    })
}

pub fn failure(error: &RequestError, dialect: Dialect) -> Response {
    let answer = Answer::new(error.reason, error.text.clone());
    let status = error.reason.status(dialect);
    (status, Json(answer.fields(true))).into_response()
}

pub fn wrong_method() -> Response {
    let answer = Answer::new(Reason::Request, "method not allowed").fields(true);
    (StatusCode::METHOD_NOT_ALLOWED, Json(answer)).into_response()
}

pub fn results(answers: Vec<Answer>, single: bool, dialect: Dialect) -> Response {
    let mut answers = answers.into_iter();
    if single {
        let answer = answers
            .next()
            .unwrap_or_else(|| Answer::new(Reason::Internal, "internal error"));
        let status = answer.reason.status(dialect);
        return (status, Json(answer.fields(true))).into_response();
    }
    let messages: Vec<_> = answers.map(|a| a.fields(false)).collect();
    Json(json!({ "success": 1, "messages": messages })).into_response()
}
