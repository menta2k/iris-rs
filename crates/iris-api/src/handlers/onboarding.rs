//! The guided setup of a sending domain (spec 038): where it stands, the choices, and the
//! activation. Sending the test message is in [`super::onboarding_test`].

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use iris_core::dkim_rotation::{dkim_record_value, is_valid_selector};
use iris_core::domain_health::DomainCheck;
use iris_core::entity::{DkimDomain, RoutingRule};
use iris_core::onboarding::{
    normalise_domain, token_hash, Choices, Onboarding, OnboardingState, TestFate, SKIPPABLE,
    TEST_HEADER,
};
use iris_core::onboarding_steps::{
    missing_required, next_step, steps, GroupState, RuleState, SimOutcome, StepInputs, StepState,
};
use iris_core::simulation::{Decision, Header, SimulatedMessage};
use iris_core::{DomainError, ErrorKind, NewDkimDomain, Permission};
use iris_policy::Target;
use iris_simulator::{simulate, Facts, Simulation};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::deliverability::new_key;
use super::simulator::{off_thread, policy, warmup_limits};
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Where the simulated message goes if no test address is chosen yet.
const SIMULATED_RECIPIENT: &str = "test@example.org";

pub(super) async fn onboarding(svc: &Services, typed: &str) -> Result<Onboarding, ApiError> {
    let domain = normalise_domain(typed)?;
    let found = svc.onboardings.get(&domain).await?;
    Ok(found.ok_or_else(|| DomainError::not_found("this domain is not being set up"))?)
}

async fn signer(svc: &Services, domain: &str) -> Result<Option<DkimDomain>, ApiError> {
    let all = svc.dkim.list().await?;
    Ok(all
        .into_iter()
        .find(|d| d.domain.eq_ignore_ascii_case(domain)))
}

/// The rule that sends the mail of the domain somewhere: the one the wizard made, else
/// one of the operator, preferring the chosen group.
fn rule_of<'a>(o: &Onboarding, rules: &'a [RoutingRule]) -> Option<&'a RoutingRule> {
    let own = rules.iter().find(|r| Some(r.id) == o.created_rule);
    // A rule of the operator that is off sends nothing: the wizard makes its own then.
    let for_domain = |r: &&RoutingRule| {
        r.enabled
            && r.match_type == "sender_domain"
            && r.match_sender_domain
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case(&o.domain))
    };
    let chosen = |r: &&RoutingRule| Some(&r.egress_pool) == o.pool.as_ref();
    own.or_else(|| rules.iter().filter(for_domain).find(chosen))
        .or_else(|| rules.iter().find(for_domain))
}

/// The SPF record for the VMTAs of the chosen group, or of all that are on without one.
async fn spf_record(svc: &Services, pool: Option<&str>) -> Result<Option<String>, ApiError> {
    let groups = svc.outbound.list_vmta_groups().await?;
    let chosen = groups.iter().find(|g| Some(g.name.as_str()) == pool);
    let of_group = |id: Uuid| chosen.is_none_or(|g| g.members.iter().any(|m| m.vmta_id == id));
    let vmtas = svc.outbound.list_vmtas().await?;
    let mut ips: Vec<&str> = vmtas
        .iter()
        .filter(|v| v.enabled && of_group(v.id))
        .map(|v| v.ip_address.as_str())
        .collect();
    ips.sort_unstable();
    ips.dedup();
    let terms: Vec<String> = ips
        .iter()
        .map(|ip| match ip.contains(':') {
            true => format!("ip6:{ip}"),
            false => format!("ip4:{ip}"),
        })
        .collect();
    Ok((!terms.is_empty()).then(|| format!("v=spf1 {} ~all", terms.join(" "))))
}

async fn group(svc: &Services, pool: Option<&str>) -> Result<Option<GroupState>, ApiError> {
    let Some(pool) = pool else { return Ok(None) };
    let groups = svc.outbound.list_vmta_groups().await?;
    let Some(group) = groups.into_iter().find(|g| g.name == pool) else {
        return Ok(None);
    };
    let vmtas = svc.outbound.list_vmtas().await?;
    let on = |id: Uuid| vmtas.iter().any(|v| v.id == id && v.enabled);
    Ok(Some(GroupState {
        enabled: group.enabled,
        usable: group.members.iter().filter(|m| on(m.vmta_id)).count(),
    }))
}

/// The message of the domain that the policy is asked about.
async fn simulated_message(svc: &Services, o: &Onboarding) -> Result<SimulatedMessage, ApiError> {
    let from = format!("onboarding@{}", o.domain);
    let mut headers = vec![Header {
        name: "From".into(),
        value: from.clone(),
    }];
    if o.state == OnboardingState::InProgress {
        headers.push(Header {
            name: TEST_HEADER.into(),
            // The simulator does not hash: it is given the hash, never the token.
            value: token_hash(&o.test_token),
        });
    }
    let listeners = svc.outbound.list_listeners().await?;
    // As Iris submits its test: to a listener that asks for a login, if there is one.
    let usable = |l: &&iris_core::entity::Listener| l.enabled && l.kind == "submission";
    let with_login = listeners.iter().filter(usable).find(|l| l.require_auth);
    let submission = with_login.or_else(|| listeners.iter().find(usable));
    let credentials = match submission.is_some_and(|l| l.require_auth) {
        true => svc.injection.list().await?,
        false => vec![],
    };
    Ok(SimulatedMessage {
        sender: from,
        recipient: o
            .test_recipient
            .clone()
            .unwrap_or_else(|| SIMULATED_RECIPIENT.into()),
        headers,
        listener: submission.map(|l| format!("{}:{}", l.bind, l.port)),
        login: credentials
            .into_iter()
            .find(|c| c.enabled)
            .map(|c| c.username),
        ..SimulatedMessage::default()
    })
}

/// What the configuration as it is saved would do with a message of the domain.
pub(super) async fn simulation(
    svc: &Services,
    o: &Onboarding,
) -> Result<Option<Simulation>, ApiError> {
    let Some(policy) = policy(svc, Target::Pending, None, false).await? else {
        return Ok(None);
    };
    let message = simulated_message(svc, o).await?;
    let facts = Facts {
        suppressed: Some(false),
        warmups: warmup_limits(svc).await?,
        message_id: None,
    };
    let result = off_thread(move || simulate(&policy.content, &message, &facts)).await?;
    Ok(Some(result))
}

fn outcome(result: &Simulation) -> SimOutcome {
    SimOutcome {
        accepted: result.decision == Decision::Accepted,
        pool: result.pool.clone(),
        signed_for: result
            .signatures
            .iter()
            .map(|s| s.domain.to_lowercase())
            .collect(),
        text: result.text.clone().unwrap_or_default(),
    }
}

/// The last test with what became of it.
async fn last_test(svc: &Services, o: &Onboarding) -> Result<Option<TestFate>, ApiError> {
    // A test that went through another group proves nothing about this one.
    let tests = svc.onboardings.tests(&o.domain, 20).await?;
    let chosen = |t: &iris_core::onboarding::OnboardingTest| Some(&t.pool) == o.pool.as_ref();
    let Some(test) = tests.into_iter().find(chosen) else {
        return Ok(None);
    };
    Ok(Some(
        svc.onboardings.fate(&test.sender, test.sent_at).await?,
    ))
}

struct View {
    steps: Vec<StepState>,
    checks: Vec<DomainCheck>,
    signer: Option<DkimDomain>,
    /// An SPF record that allows the addresses the mail of the domain leaves from.
    spf: Option<String>,
    pending: bool,
}

/// Everything about the setup as it is now. Nothing here is remembered (FR-003).
async fn view(svc: &Services, o: &Onboarding) -> Result<View, ApiError> {
    let signer = signer(svc, &o.domain).await?;
    let on = signer.as_ref().filter(|d| d.enabled);
    // A DNS that fails leaves the checks out: unknown, never wrong.
    let checks = match on {
        Some(_) => svc.domain_checker.check(&o.domain).await.map(|h| h.results),
        None => Ok(vec![]),
    }
    .unwrap_or_default();
    let verp = svc.policy.return_addresses().await?;
    let bounce =
        Some(verp.default_bounce_domain.as_str()).filter(|d| verp.enabled && !d.is_empty());
    let rules = svc.outbound.list_routing_rules().await?;
    let rule = rule_of(o, &rules).map(|r| RuleState {
        enabled: r.enabled,
        pool: r.egress_pool.clone(),
    });
    // Not run without a group: there is nothing to expect yet.
    let simulated = match &o.pool {
        Some(_) => simulation(svc, o).await.ok().flatten(),
        None => None,
    };
    let pending = svc.policy.status(svc.cluster_enabled).await?.drift;
    let fate = last_test(svc, o).await?;
    let steps = steps(&StepInputs {
        onboarding: o,
        selector: on.map(|d| d.selector.as_str()),
        checks: &checks,
        bounce_domain: bounce,
        group: group(svc, o.pool.as_deref()).await?,
        rule,
        simulation: simulated.as_ref().map(outcome),
        pending_changes: pending,
        test: fate.as_ref(),
    });
    let spf = spf_record(svc, o.pool.as_deref()).await?;
    Ok(View {
        steps,
        checks,
        signer,
        spf,
        pending,
    })
}

fn view_json(o: &Onboarding, v: &View) -> Value {
    // Every record, also those that are right already (FR-008). `value` is what to
    // publish; null where the published record needs no change.
    let record = |check: &str, name: String, known: Option<String>| {
        let found = v.checks.iter().find(|c| c.check == check);
        let expected = found.and_then(|c| c.expected.as_ref());
        json!({ "check": check, "type": "TXT",
            "name": expected.map_or(name, |e| e.name.clone()),
            "value": expected.map(|e| e.value.clone()).or(known),
            "status": found.map_or(iris_core::domain_health::HealthStatus::Unknown, |c| c.status),
            "detail": found.map(|c| c.detail.as_str()), "advice": found.map(|c| c.advice.as_str()) })
    };
    let ok = iris_core::domain_health::HealthStatus::Ok;
    let spf_ok = v.checks.iter().any(|c| c.check == "spf" && c.status == ok);
    let key = v.signer.as_ref();
    let records: Vec<Value> = key
        .map(|d| {
            let name = format!("{}._domainkey.{}", d.selector, d.domain);
            record("dkim", name, Some(dkim_record_value(&d.public_key)))
        })
        .into_iter()
        .chain([
            record("spf", o.domain.clone(), v.spf.clone().filter(|_| !spf_ok)),
            record("dmarc", format!("_dmarc.{}", o.domain), None),
        ])
        .collect();
    let dkim = v.signer.as_ref().map(|d| {
        json!({ "id": d.id, "selector": d.selector, "enabled": d.enabled,
            "name": format!("{}._domainkey.{}", d.selector, d.domain),
            "value": dkim_record_value(&d.public_key) })
    });
    json!({
        "onboarding": o,
        "steps": v.steps,
        "next_step": next_step(&v.steps).map(|s| s.key),
        "records": records,
        "dkim": dkim,
        "pending_changes": v.pending,
    })
}

async fn shown(svc: &Services, o: &Onboarding) -> Result<Json<Value>, ApiError> {
    let view = view(svc, o).await?;
    Ok(Json(json!({ "data": view_json(o, &view) })))
}

#[utoipa::path(get, path = "/api/v1/onboardings", responses(
    (status = 200, description = "The sending domains that are or were set up with the wizard, \
        last changed first: `domain`, `state` (`in_progress`, `active`, `abandoned`), `pool`, \
        `started_by`, `started_at`, `updated_at`"),
    (status = 403, description = "`dkim:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let all = s.services()?.onboardings.list().await?;
    Ok(Json(json!({ "data": all })))
}

#[derive(Debug, Deserialize)]
pub struct StartBody {
    pub domain: String,
    /// For the DKIM key that is generated; by default one with today's date.
    #[serde(default)]
    pub selector: Option<String>,
}

/// Start the setup of a domain, or open the one that exists. Iris generates the DKIM key
/// itself; no key is accepted here.
#[utoipa::path(post, path = "/api/v1/onboardings",
    request_body(content = Object, description = "`domain`, and optionally the `selector` of \
        the DKIM key that Iris generates if the domain has none"),
    responses((status = 201, description = "Started; as `GET /onboardings/{domain}`"),
        (status = 200, description = "It was being set up already"),
        (status = 400, description = "Not a domain name, or an unusable selector"),
        (status = 403, description = "`dkim:write` is missing")))]
pub async fn start(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<StartBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    let domain = normalise_domain(&b.domain)?;
    let selector = match b.selector.map(|s| s.trim().to_string()) {
        Some(s) if !s.is_empty() => s,
        _ => Utc::now().format("s%Y%m%d").to_string(),
    };
    if !is_valid_selector(&selector) {
        return Err(DomainError::validation("the selector is not valid").into());
    }
    let running = svc.onboardings.get(&domain).await?;
    let running = running.filter(|o| o.state != OnboardingState::Abandoned);
    let existing = signer(svc, &domain).await?;
    let generated = running.is_none() && existing.is_none();
    if let (None, Some(key)) = (&running, existing.as_ref().filter(|k| !k.enabled)) {
        // Setting the domain up means signing its mail: a key that is off is switched on.
        svc.dkim.set_enabled(key.id, true).await?;
        let detail = json!({ "enabled": true, "by": "onboarding" });
        record_action(
            svc,
            &u,
            "dkim.update",
            ("dkim_domain", domain.clone()),
            true,
            detail,
        )
        .await;
    }
    if generated {
        // The private key is made here and encrypted at rest; it is never shown.
        let (key, _) = new_key(None)?;
        let private_key_enc = svc.auth.cipher().encrypt_str(&key.private_pem)?;
        let new = NewDkimDomain {
            domain: domain.clone(),
            selector: selector.clone(),
            private_key_enc,
            public_key: key.public_b64,
        };
        svc.dkim.create(new).await?;
        let detail = json!({ "selector": selector, "imported": false, "by": "onboarding" });
        record_action(
            svc,
            &u,
            "dkim.create",
            ("dkim_domain", domain.clone()),
            true,
            detail,
        )
        .await;
    }
    let token = Uuid::new_v4().simple().to_string();
    let (o, made) = svc
        .onboardings
        .start(&domain, &u.0.email, &token, generated)
        .await?;
    if made {
        let detail = json!({ "generated_dkim": generated });
        record_action(
            svc,
            &u,
            "onboarding.start",
            ("onboarding", domain),
            true,
            detail,
        )
        .await;
    }
    let status = if made {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, shown(svc, &o).await?))
}

/// Where the setup of a domain stands, checked now.
#[utoipa::path(get, path = "/api/v1/onboardings/{domain}",
    params(("domain" = String, Path)),
    responses((status = 200, description = "`onboarding` (the choices), the twelve `steps` each \
            with `key`, `title`, `status` (`done`, `warning`, `missing`, `unknown`), `required` \
            and `detail`, the `next_step`, the DNS `records` to publish with their state, the \
            `dkim` record, and whether there are `pending_changes`"),
        (status = 404, description = "This domain is not being set up"),
        (status = 403, description = "`dkim:read` is missing")))]
pub async fn get(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    shown(svc, &o).await
}

#[derive(Debug, Default, Deserialize)]
pub struct ChoiceBody {
    #[serde(default)]
    pub pool: Option<String>,
    #[serde(default)]
    pub listeners: Option<Vec<Uuid>>,
    #[serde(default)]
    pub test_recipient: Option<String>,
    #[serde(default)]
    pub skipped: Option<Vec<String>>,
}

pub(super) fn is_address(a: &str) -> bool {
    let plain = !a
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c));
    matches!(a.rsplit_once('@'), Some((user, domain))
        if plain && !user.is_empty() && !user.contains('@') && iris_core::is_valid_domain(domain))
}

async fn checked(svc: &Services, b: ChoiceBody) -> Result<Choices, ApiError> {
    let pool = b.pool.map(|p| p.trim().to_string());
    if let Some(pool) = &pool {
        let groups = svc.outbound.list_vmta_groups().await?;
        if !groups.iter().any(|g| &g.name == pool) {
            return Err(DomainError::validation(format!("there is no group {pool}")).into());
        }
    }
    if let Some(chosen) = &b.listeners {
        let listeners = svc.outbound.list_listeners().await?;
        if !chosen
            .iter()
            .all(|id| listeners.iter().any(|l| l.id == *id))
        {
            return Err(DomainError::validation("one of the listeners does not exist").into());
        }
    }
    let test_recipient = b.test_recipient.map(|a| a.trim().to_string());
    if test_recipient.as_deref().is_some_and(|a| !is_address(a)) {
        return Err(DomainError::validation("the test address is not an email address").into());
    }
    if let Some(skipped) = &b.skipped {
        if !skipped.iter().all(|s| SKIPPABLE.contains(&s.as_str())) {
            return Err(
                DomainError::validation("only dmarc and bounce_domain can be left out").into(),
            );
        }
    }
    Ok(Choices {
        pool,
        listeners: b.listeners,
        test_recipient,
        skipped: b.skipped,
    })
}

/// Choose the group, the listeners, the test address, or what to leave out. Choosing a
/// group makes the rule of the domain, switched off until the activation.
#[utoipa::path(patch, path = "/api/v1/onboardings/{domain}",
    params(("domain" = String, Path)),
    request_body(content = Object, description = "Any of `pool` (a VMTA group), `listeners` \
        (ids), `test_recipient` and `skipped` (of `dmarc`, `bounce_domain`)"),
    responses((status = 200, description = "As `GET /onboardings/{domain}`"),
        (status = 400, description = "An unknown group or listener, or an unusable address"),
        (status = 403, description = "`routing:write` is missing")))]
pub async fn choose(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
    Json(b): Json<ChoiceBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    let before = onboarding(svc, &domain).await?;
    if before.state == OnboardingState::Abandoned {
        return Err(DomainError::conflict("this setup was abandoned; start it again").into());
    }
    let choices = checked(svc, b).await?;
    let pool = choices.pool.clone();
    let o = svc.onboardings.choose(&before.domain, choices).await?;
    if let Some(pool) =
        pool.filter(|p| Some(p) != before.pool.as_ref() || before.created_rule.is_none())
    {
        let rules = svc.outbound.list_routing_rules().await?;
        let own = rule_of(&o, &rules).filter(|r| Some(r.id) != o.created_rule);
        // A rule of the operator that already does this is left alone.
        if own.is_none_or(|r| r.egress_pool != pool) {
            let rule = svc.onboardings.set_rule(&o.domain, &pool).await?;
            let detail = json!({ "pool": pool, "rule": rule });
            let target = ("onboarding", o.domain.clone());
            record_action(svc, &u, "onboarding.rule", target, true, detail).await;
        }
    }
    let o = onboarding(svc, &o.domain).await?;
    shown(svc, &o).await
}

/// What the saved configuration would do with a message of the domain, in full.
#[utoipa::path(post, path = "/api/v1/onboardings/{domain}/simulate",
    params(("domain" = String, Path)),
    responses((status = 200, description = "The simulator's `result`, or null if there is no \
            configuration yet"),
        (status = 403, description = "`tools:read` is missing")))]
pub async fn simulate_domain(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ToolsRead)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    let result = simulation(svc, &o).await?.map(|mut r| {
        // The line about the header of the test says nothing to the reader.
        let hash = token_hash(&o.test_token);
        r.steps.retain(|step| !step.text.contains(&hash));
        r
    });
    Ok(Json(json!({ "data": { "result": result } })))
}

/// Make the domain live: its rule is switched on and it is put on the Allowed From list
/// of the chosen listeners. Needs Apply config afterwards.
#[utoipa::path(post, path = "/api/v1/onboardings/{domain}/activate",
    params(("domain" = String, Path)),
    responses((status = 200, description = "Activated; `listeners` names the lists that got \
            the domain. As `GET /onboardings/{domain}` otherwise"),
        (status = 409, description = "`STEPS_MISSING`: required steps are not done; the message \
            names them"),
        (status = 403, description = "`routing:write` or `vmta:write` is missing")))]
pub async fn activate(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    if o.state == OnboardingState::Abandoned {
        return Err(DomainError::conflict("this setup was abandoned; start it again").into());
    }
    let now = view(svc, &o).await?;
    let open = missing_required(&now.steps);
    if !open.is_empty() {
        let titles: Vec<&str> = now
            .steps
            .iter()
            .filter(|s| open.contains(&s.key))
            .map(|s| s.title)
            .collect();
        let text = format!("not done yet: {}", titles.join(", "));
        return Err(DomainError::new(ErrorKind::Conflict, "STEPS_MISSING", text).into());
    }
    let done = svc.onboardings.activate(&o.domain, &u.0.email).await?;
    let detail = json!({ "rule": done.rule, "listeners": done.listeners, "pool": o.pool });
    record_action(
        svc,
        &u,
        "onboarding.activate",
        ("onboarding", o.domain.clone()),
        true,
        detail,
    )
    .await;
    let o = onboarding(svc, &o.domain).await?;
    let view = view(svc, &o).await?;
    let mut data = view_json(&o, &view);
    data["listeners"] = json!(done.listeners);
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Default, Deserialize)]
pub struct AbandonBody {
    /// What the wizard made and shall go: `rule`, `dkim`.
    #[serde(default)]
    pub remove: Vec<String>,
}

/// Give the setup up. Only what the wizard itself made can be removed with it, and only
/// what is named: the rule is deleted, the DKIM key is switched off.
#[utoipa::path(delete, path = "/api/v1/onboardings/{domain}",
    params(("domain" = String, Path)),
    request_body(content = Object, description = "`remove`: any of `rule` and `dkim`"),
    responses((status = 200, description = "`removed` names what went"),
        (status = 400, description = "Something else than `rule` or `dkim`"),
        (status = 409, description = "The setup is not in progress"),
        (status = 403, description = "`routing:write` is missing, or `dkim:write` for `dkim`")))]
pub async fn abandon(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
    body: Option<Json<AbandonBody>>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    let o = onboarding(svc, &domain).await?;
    if o.state != OnboardingState::InProgress {
        let text = "only a setup that is in progress can be abandoned; an active domain is \
                    changed on its own pages";
        return Err(DomainError::conflict(text).into());
    }
    let remove = body.map(|Json(b)| b.remove).unwrap_or_default();
    if !remove.iter().all(|r| r == "rule" || r == "dkim") {
        return Err(DomainError::validation("only rule and dkim can be removed").into());
    }
    let wants = |what: &str| remove.iter().any(|r| r == what);
    let dkim = wants("dkim") && o.created_dkim;
    if dkim {
        u.require(Permission::DkimWrite)?;
    }
    let rule = wants("rule") && o.created_rule.is_some();
    svc.onboardings.abandon(&o.domain, rule).await?;
    if let (true, Some(signer)) = (dkim, signer(svc, &o.domain).await?) {
        svc.dkim.set_enabled(signer.id, false).await?;
    }
    let removed: Vec<&str> = [("rule", rule), ("dkim", dkim)]
        .into_iter()
        .filter_map(|(what, gone)| gone.then_some(what))
        .collect();
    let detail = json!({ "removed": removed });
    record_action(
        svc,
        &u,
        "onboarding.abandon",
        ("onboarding", o.domain.clone()),
        true,
        detail,
    )
    .await;
    Ok(Json(json!({ "data": { "removed": removed } })))
}
