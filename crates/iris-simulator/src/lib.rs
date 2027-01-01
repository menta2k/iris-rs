//! Runs a generated policy for a message that is only described (spec 019). The policy
//! itself runs, in a sandbox: it has no files, no network, no commands and no
//! environment, and is stopped if it takes too long or too much memory.

mod host;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iris_core::simulation::{Decision, Expected, Header, SimulatedMessage};
use iris_core::{DomainError, DomainResult};
use mlua::serde::SerializeOptions;
use mlua::{HookTriggers, Lua, LuaOptions, LuaSerdeExt, StdLib, VmState};
use serde::{Deserialize, Serialize};

const PRELUDE: &str = include_str!("prelude.lua");
const MAX_MEMORY: usize = 64 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(2);
/// How often the time is checked.
const INSTRUCTIONS: u32 = 10_000;

/// What the policy would read from Redis.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Of the recipient. `None`: must not be told.
    pub suppressed: Option<bool>,
    /// The present limits by `<VMTA id>:<address>`.
    pub warmups: BTreeMap<String, String>,
    /// Decides which address a pinned group uses.
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub event: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vmta_id: Option<String>,
    pub name: String,
    pub ip: Option<String>,
    /// Between 0 and 1.
    pub share: f64,
    pub proxy: Option<String>,
    pub tls: Option<String>,
    pub ehlo: Option<String>,
    pub limits: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub domain: String,
    pub selector: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Simulation {
    pub decision: Decision,
    pub code: Option<u16>,
    pub text: Option<String>,
    pub listener: Option<String>,
    pub route: Option<String>,
    pub destination: Option<String>,
    pub queue: Option<String>,
    pub pool: Option<String>,
    pub sources: Vec<Source>,
    pub signatures: Vec<Signature>,
    pub sender_after: Option<String>,
    pub headers_added: Vec<Header>,
    pub steps: Vec<Step>,
    /// Structured routing evidence captured by the isolated runtime.
    #[serde(default, skip_serializing)]
    pub policy_rule: Option<String>,
    #[serde(default, skip_serializing)]
    pub egress_origin: Option<String>,
    /// What the policy used and the simulator does not know.
    pub unknown: Vec<String>,
}

impl Simulation {
    fn stopped(text: &str) -> Self {
        Self {
            decision: Decision::Unknown,
            code: None,
            text: None,
            listener: None,
            route: None,
            destination: None,
            queue: None,
            pool: None,
            sources: vec![],
            signatures: vec![],
            sender_after: None,
            headers_added: vec![],
            steps: vec![Step {
                event: "error".into(),
                text: text.into(),
            }],
            policy_rule: None,
            egress_origin: None,
            unknown: vec![],
        }
    }

    #[must_use]
    pub fn meets(&self, expected: &Expected) -> bool {
        let same = |want: &Option<String>, is: &Option<String>| want.is_none() || want == is;
        self.decision == expected.decision
            && same(&expected.pool, &self.pool)
            && same(&expected.route, &self.route)
    }

    /// The names of the parts that differ. Steps only explain the other parts.
    #[must_use]
    pub fn differences(&self, other: &Self) -> Vec<&'static str> {
        [
            ("decision", self.decision != other.decision),
            ("code", self.code != other.code),
            ("text", self.text != other.text),
            ("listener", self.listener != other.listener),
            ("route", self.route != other.route),
            ("destination", self.destination != other.destination),
            ("queue", self.queue != other.queue),
            ("pool", self.pool != other.pool),
            ("sources", self.sources != other.sources),
            ("signatures", self.signatures != other.signatures),
            ("sender_after", self.sender_after != other.sender_after),
            ("headers_added", self.headers_added != other.headers_added),
            ("unknown", self.unknown != other.unknown),
        ]
        .into_iter()
        .filter_map(|(name, differs)| differs.then_some(name))
        .collect()
    }
}

#[derive(Serialize)]
struct Input<'a> {
    sender: &'a str,
    recipient: &'a str,
    headers: &'a [Header],
    client_ip: String,
    listener: Option<&'a str>,
    login: Option<&'a str>,
    spam_action: &'a str,
    spam_answer: String,
    suppressed: Option<bool>,
    warmups: &'a BTreeMap<String, String>,
    id: &'a str,
    now: u64,
}

fn input<'a>(message: &'a SimulatedMessage, facts: &'a Facts) -> Input<'a> {
    let some = |text: &'a Option<String>| text.as_deref().filter(|t| !t.is_empty());
    let (action, score) = message.spam_result.verdict();
    Input {
        sender: &message.sender,
        recipient: &message.recipient,
        headers: &message.headers,
        client_ip: message
            .client_ip
            .map_or_else(|| "127.0.0.1".into(), |ip| ip.to_string()),
        listener: some(&message.listener),
        login: some(&message.login),
        spam_action: action,
        spam_answer: serde_json::json!({ "action": action, "score": score }).to_string(),
        suppressed: facts.suppressed,
        warmups: &facts.warmups,
        id: some(&facts.message_id).unwrap_or("00000000000011f08000000000000000"),
        now: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    }
}

/// Lua without anything that reaches out of it.
fn sandbox(expired: &Arc<AtomicBool>) -> mlua::Result<Lua> {
    let libraries = StdLib::STRING | StdLib::TABLE | StdLib::MATH;
    let lua = Lua::new_with(libraries, LuaOptions::default())?;
    let globals = lua.globals();
    for name in [
        "dofile",
        "loadfile",
        "load",
        "print",
        "collectgarbage",
        "warn",
    ] {
        globals.set(name, mlua::Nil)?;
    }
    globals
        .get::<mlua::Table>("string")?
        .set("dump", mlua::Nil)?;
    lua.set_memory_limit(MAX_MEMORY)?;
    let (end, expired) = (Instant::now() + MAX_TIME, Arc::clone(expired));
    let triggers = HookTriggers::new().every_nth_instruction(INSTRUCTIONS);
    lua.set_hook(triggers, move |_, _| {
        if Instant::now() < end {
            return Ok(VmState::Continue);
        }
        expired.store(true, Ordering::Relaxed);
        Err(mlua::Error::runtime("the time is over"))
    })?;
    Ok(lua)
}

fn run(
    policy: &str,
    message: &SimulatedMessage,
    facts: &Facts,
    expired: &Arc<AtomicBool>,
) -> mlua::Result<Simulation> {
    let lua = sandbox(expired)?;
    let options = SerializeOptions::new()
        .serialize_none_to_null(false)
        .set_array_metatable(false);
    let input = lua.to_value_with(&input(message, facts), options)?;
    // The policy sees only what the prelude gives it. Text only: no compiled code.
    let start = lua.create_function({
        let policy = policy.to_string();
        move |lua, env: mlua::Table| {
            lua.load(policy.as_str())
                .set_name("=policy")
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(env)
                .exec()
        }
    })?;
    let result: mlua::Value = lua.load(PRELUDE).set_name("=simulator").call((
        start,
        input,
        host::functions(&lua, policy, expired)?,
    ))?;
    lua.from_value(result)
}

/// What `policy` does with `message`. Takes up to two seconds of one processor.
///
/// # Errors
/// If the message is not usable.
pub fn simulate(
    policy: &str,
    message: &SimulatedMessage,
    facts: &Facts,
) -> DomainResult<Simulation> {
    message.validate()?;
    let expired = Arc::new(AtomicBool::new(false));
    let result = run(policy, message, facts, &expired);
    if expired.load(Ordering::Relaxed) {
        return Ok(Simulation::stopped(
            "The policy was stopped after 2 seconds, so the result is unknown.",
        ));
    }
    match result {
        Ok(result) => Ok(result),
        Err(mlua::Error::MemoryError(_)) => Ok(Simulation::stopped(
            "The policy was stopped because it uses more than 64 MB, so the result is unknown.",
        )),
        Err(e) => Err(DomainError::internal(format!("simulate: {e}"))),
    }
}
