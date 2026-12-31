//! The test message of a sending domain that is being set up (spec 038 FR-015, FR-016).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::onboarding::{
    Choices, NewOnboardingTest, Onboarding, OnboardingState, TESTS_PER_HOUR, TEST_HEADER,
};
use iris_core::{DomainError, ErrorKind, Permission};
use iris_mta::{text_message, Submission, TextMessage};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::onboarding::{is_address, onboarding};
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Tests shown with their fate.
const SHOWN: i64 = 5;

#[derive(Debug, Default, Deserialize)]
pub struct TestBody {
    /// Kept as the test address of the setup. Without it, the one that was chosen.
    #[serde(default)]
    pub recipient: Option<String>,
}

fn refused(code: &'static str, text: impl Into<String>) -> ApiError {
    DomainError::new(ErrorKind::Rejected, code, text).into()
}

/// What to sign in to the mail server with, if there is an enabled credential.
async fn credentials(svc: &Services) -> Result<Option<(String, String)>, ApiError> {
    let all = svc.injection.list().await?;
    let Some(first) = all.into_iter().find(|c| c.enabled) else {
        return Ok(None);
    };
    let Some(material) = svc.injection.auth_material(&first.username).await? else {
        return Ok(None);
    };
    let password = svc.auth.cipher().decrypt_str(&material.password_enc)?;
    Ok(Some((first.username, password)))
}

/// The message, from an address that only this test has: the mail log is searched for it.
fn message(o: &Onboarding, sender: &str, to: &str, id: &str) -> Result<String, DomainError> {
    let body = format!(
        "This is a test message of Iris for the sending domain {}.\r\n\
         It shows that mail of this domain is signed and delivered. You can delete it.\r\n",
        o.domain
    );
    let text = text_message(&TextMessage {
        from: sender,
        to,
        subject: &format!("Test message for {}", o.domain),
        id,
        body: &body,
    })?;
    // Before the activation the token chooses the group; the policy takes it off again.
    Ok(match o.state {
        OnboardingState::InProgress => format!("{TEST_HEADER}: {}\r\n{text}", o.test_token),
        _ => text,
    })
}

async fn recipient(
    svc: &Services,
    o: &Onboarding,
    typed: Option<String>,
) -> Result<String, ApiError> {
    let to = match typed
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
    {
        Some(typed) => {
            let choices = Choices {
                test_recipient: Some(typed.clone()),
                ..Choices::default()
            };
            if !is_address(&typed) {
                return Err(
                    DomainError::validation("the test address is not an email address").into(),
                );
            }
            svc.onboardings.choose(&o.domain, choices).await?;
            typed
        }
        None => o
            .test_recipient
            .clone()
            .ok_or_else(|| DomainError::validation("give the address that the test goes to"))?,
    };
    if svc.suppressions.is_suppressed(&to.to_lowercase()).await? {
        return Err(refused(
            "SUPPRESSED",
            format!("{to} is suppressed, so a test to it proves nothing: use another address"),
        ));
    }
    Ok(to)
}

/// Send one test message of the domain through its group.
#[utoipa::path(post, path = "/api/v1/onboardings/{domain}/test",
    params(("domain" = String, Path)),
    request_body(content = Object, description = "Optional `recipient`; by default the test \
        address that was chosen"),
    responses((status = 202, description = "KumoMTA has the message; `sender` is the address it \
            was sent from"),
        (status = 400, description = "No usable address"),
        (status = 409, description = "`APPLY_FIRST`: the configuration has changes that are not \
            applied, or no group is chosen"),
        (status = 422, description = "`TOO_MANY_TESTS` (5 an hour), `SUPPRESSED`, or the mail \
            server refused the message"),
        (status = 403, description = "`routing:write` is missing")))]
pub async fn send(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
    body: Option<Json<TestBody>>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    if o.state == OnboardingState::Abandoned || o.pool.is_none() {
        return Err(DomainError::conflict("choose a group for this domain first").into());
    }
    if svc.policy.status(svc.cluster_enabled).await?.drift {
        let text = "use Apply config first: the test needs the applied configuration";
        return Err(DomainError::new(ErrorKind::Conflict, "APPLY_FIRST", text).into());
    }
    let to = recipient(svc, &o, body.and_then(|Json(b)| b.recipient)).await?;
    let id = Uuid::new_v4().simple().to_string();
    let sender = format!("onboarding-{}@{}", &id[..12], o.domain);
    let submission = Submission {
        sender: sender.clone(),
        recipients: vec![to.clone()],
        message: message(&o, &sender, &to, &id)?,
        credentials: credentials(svc).await?,
    };
    // Noted before it is sent, so that tests sent at the same moment cannot pass the limit
    // together. One that the mail server refuses counts as well.
    let node = svc.leadership.state().node_id.as_str().to_string();
    let new = NewOnboardingTest {
        domain: &o.domain,
        sender: &sender,
        recipient: &to,
        node: &node,
        by: &u.0.email,
        pool: o.pool.as_deref().unwrap_or_default(),
    };
    let test = svc.onboardings.reserve_test(new, TESTS_PER_HOUR).await?;
    let receipt = svc.submitter.submit(&submission).await?;
    if let Some(rejection) = receipt.rejected.first() {
        let text = format!("the mail server refused it: {}", rejection.reason);
        return Err(refused("REFUSED", text));
    }
    let detail = json!({ "recipient": to, "node": node });
    record_action(
        svc,
        &u,
        "onboarding.test",
        ("onboarding", o.domain.clone()),
        true,
        detail,
    )
    .await;
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": test }))))
}

/// The last tests of the domain and what became of each.
#[utoipa::path(get, path = "/api/v1/onboardings/{domain}/tests",
    params(("domain" = String, Path)),
    responses((status = 200, description = "Newest first: `recipient`, `node`, `sent_by`, \
            `sent_at` and the `fate` from the mail log: `status` (`delivered`, `deferred`, \
            `bounced`, `expired`, `accepted`, `unknown`), `answer`, `cause`, `source`, `at`"),
        (status = 403, description = "`mail:read` is missing")))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    let mut shown = vec![];
    for test in svc.onboardings.tests(&o.domain, SHOWN).await? {
        let fate = svc.onboardings.fate(&test.sender, test.sent_at).await?;
        let mut item = json!(test);
        item["fate"] = json!(fate);
        shown.push(item);
    }
    Ok(Json(json!({ "data": shown })))
}
