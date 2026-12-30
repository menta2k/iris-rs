//! Hands the messages of a request over, several at a time.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use iris_core::idempotence::{Claim, IdempotenceStore, Settlement, Ticket};
use iris_core::{DomainError, ErrorKind, InjectionCredential};
use iris_mta::{Rejection, Stage, Submission, Submitter, Times};
use serde_json::value::RawValue;
use tokio::time::Instant;

use super::reply::{Answer, Reason};
use super::request::{id_of, prepare, Order, Prepared};
use crate::state::Services;

/// Messages of one request that are under way together.
const AT_ONCE: usize = 8;
/// A handover that has begun may go on for this long after the time is up.
const GRACE: Duration = Duration::from_secs(10);

/// Pauses in seconds until a result is recorded, if Valkey is away.
const SETTLE_AGAIN: [u64; 9] = [1, 2, 5, 10, 20, 40, 60, 120, 300];

const TOO_LATE: &str = "not attempting because message injection has taken too long";
const SKIPPED_TOO_LATE: &str = "not attempting because previous messages have taken too long";
const SKIPPED: &str = "not attempting due to previous internal errors";

struct Batch<'a> {
    submitter: &'a Arc<dyn Submitter>,
    keys: &'a Arc<dyn IdempotenceStore>,
    credential: &'a InjectionCredential,
    login: (String, String),
    times: Times,
    /// An internal error happened, so do not start more.
    broken: AtomicBool,
}

/// The results, in the order of the messages.
pub async fn run(
    svc: &Services,
    credential: &InjectionCredential,
    login: (String, String),
    order: Order<'_>,
) -> Vec<Answer> {
    let start_by = Instant::now() + order.time;
    let batch = Batch {
        submitter: &svc.submitter,
        keys: &svc.idempotence,
        credential,
        login,
        times: Times {
            start_by,
            finish_by: start_by + GRACE,
        },
        broken: AtomicBool::new(false),
    };
    let batch = &batch;
    let numbered = order.messages.into_iter().enumerate();
    let all: Vec<_> = numbered
        .map(|(i, m)| async move { (i, batch.one(m).await) })
        .collect();
    // Not in order, so that a slow message does not hold up the others.
    let done = futures::stream::iter(all).buffer_unordered(AT_ONCE);
    let mut done: Vec<_> = done.collect().await;
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, answer)| answer).collect()
}

fn internal(e: &DomainError) -> Answer {
    Answer::new(Reason::Internal, format!("internal error: {}", e.message))
}

impl Batch<'_> {
    async fn one(&self, raw: &RawValue) -> Answer {
        let answer = if self.broken.load(Relaxed) {
            Answer::new(Reason::SkippedAfterError, SKIPPED)
        } else if Instant::now() >= self.times.start_by {
            Answer::new(Reason::SkippedTooLate, SKIPPED_TOO_LATE)
        } else {
            self.attempt(raw).await
        };
        if answer.reason == Reason::Internal {
            self.broken.store(true, Relaxed);
        }
        Answer {
            id: id_of(raw),
            ..answer
        }
    }

    async fn attempt(&self, raw: &RawValue) -> Answer {
        let max = usize::try_from(self.credential.max_recipients).unwrap_or(0);
        let prepared = match prepare(raw, max) {
            Ok(prepared) => prepared,
            Err(e) if e.kind() == ErrorKind::Validation => {
                return Answer::new(Reason::Validation, e.message)
            }
            Err(e) => return internal(&e),
        };
        let Some(key) = prepared.key.clone() else {
            return self.hand_over(prepared).await.0;
        };
        let answer = match self.keys.claim(self.credential.id, &key).await {
            Err(e) => internal(&e),
            Ok(Claim::Done) => Answer::new(Reason::Duplicate, ""),
            Ok(Claim::Busy) => Answer::new(
                Reason::DuplicateInProgress,
                "another request with the same idempotence_key is in progress",
            ),
            Ok(Claim::Granted(ticket)) => {
                let (answer, settlement) = self.hand_over(prepared).await;
                self.settle(&ticket, settlement).await;
                answer
            }
        };
        Answer {
            keyed: true,
            ..answer
        }
    }

    async fn settle(&self, ticket: &Ticket, settlement: Settlement) {
        let Err(e) = self.keys.settle(ticket, settlement).await else {
            return;
        };
        tracing::warn!(
            ?settlement,
            "an idempotence key could not be recorded yet: {e}"
        );
        let (keys, ticket) = (self.keys.clone(), ticket.clone());
        tokio::spawn(async move {
            for seconds in SETTLE_AGAIN {
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                if keys.settle(&ticket, settlement).await.is_ok() {
                    return;
                }
            }
            tracing::error!(?settlement, "an idempotence key was not recorded");
        });
    }

    async fn hand_over(&self, prepared: Prepared) -> (Answer, Settlement) {
        let message_id = prepared.built.message_id;
        let submission = Submission {
            sender: prepared.sender,
            recipients: prepared.recipients,
            message: prepared.built.message,
            credentials: Some(self.login.clone()),
        };
        let first = match self.submitter.submit_within(&submission, self.times).await {
            Ok(receipt) => receipt,
            Err(e) => {
                return match (e.stage, e.error.kind()) {
                    (Stage::Waiting, _) => {
                        (Answer::new(Reason::TooLate, TOO_LATE), Settlement::Free)
                    }
                    (_, ErrorKind::Validation) => (
                        Answer::new(Reason::Validation, e.error.message),
                        Settlement::Free,
                    ),
                    (Stage::NotTaken, _) => (internal(&e.error), Settlement::Free),
                    (Stage::Unknown, _) => (internal(&e.error), Settlement::Unknown),
                }
            }
        };
        let simulated = first.simulated;
        let mut accepted = first.accepted;
        let (mut refused, mut later): (Vec<_>, Vec<_>) =
            first.rejected.into_iter().partition(|r| r.permanent);
        let mut uncertain = first.uncertain;
        if !later.is_empty() && !uncertain {
            let again = Submission {
                recipients: later.iter().map(|r| r.address.clone()).collect(),
                ..submission
            };
            match self.submitter.submit_within(&again, self.times).await {
                Ok(second) => {
                    accepted += second.accepted;
                    uncertain = second.uncertain;
                    let (gone, still) = second.rejected.into_iter().partition(|r| r.permanent);
                    refused.extend::<Vec<_>>(gone);
                    later = still;
                }
                Err(e) => uncertain = e.stage == Stage::Unknown,
            }
        }
        let (answer, settlement) = judge(accepted, refused, later, message_id, simulated);
        // Those who may have it must not get it twice.
        let settlement = if uncertain {
            Settlement::Unknown
        } else {
            settlement
        };
        (answer, settlement)
    }
}

/// Some without the message are worse than some with two, so a temporary refusal is
/// a failure, and the key is free for the next attempt.
fn judge(
    accepted: usize,
    refused: Vec<Rejection>,
    later: Vec<Rejection>,
    message_id: Option<String>,
    simulated: bool,
) -> (Answer, Settlement) {
    let list = |all: &[Rejection]| {
        let all: Vec<_> = all
            .iter()
            .map(|r| format!("{}: {}", r.address, r.reason))
            .collect();
        all.join("; ")
    };
    if !later.is_empty() {
        let text = format!(
            "internal error: {} accepted, {} not accepted for now: {}",
            accepted,
            later.len(),
            list(&later)
        );
        let answer = Answer {
            rejected: refused.into_iter().chain(later).collect(),
            ..Answer::new(Reason::Internal, text)
        };
        return (answer, Settlement::Free);
    }
    if accepted == 0 {
        let text = format!("no recipient was accepted: {}", list(&refused));
        let answer = Answer {
            rejected: refused,
            ..Answer::new(Reason::Validation, text)
        };
        return (answer, Settlement::Free);
    }
    let answer = Answer {
        message_id,
        rejected: refused,
        simulated,
        ..Answer::new(Reason::Success, "")
    };
    (answer, Settlement::Done)
}
