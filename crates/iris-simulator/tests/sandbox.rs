//! The policy cannot reach out of the sandbox and is stopped in time.

use std::time::{Duration, Instant};

use iris_core::simulation::{Decision, SimulatedMessage};
use iris_simulator::{simulate, Facts, Simulation};

fn run(body: &str) -> Simulation {
    let policy = format!(
        "local kumo = require 'kumo'
kumo.on('init', function() kumo.start_esmtp_listener {{ listen = '0.0.0.0:25', relay_hosts = {{ '127.0.0.1' }} }} end)
kumo.on('smtp_server_message_received', function(msg)
{body}
end)"
    );
    let message = SimulatedMessage {
        sender: "a@example.com".into(),
        recipient: "b@example.org".into(),
        ..Default::default()
    };
    simulate(&policy, &message, &Facts::default()).unwrap()
}

fn why(s: &Simulation) -> String {
    s.steps.last().map(|s| s.text.clone()).unwrap_or_default()
}

#[test]
fn a_harmless_policy_accepts() {
    let s = run("");
    assert_eq!(s.decision, Decision::Accepted, "{s:?}");
    assert_eq!(s.queue.as_deref(), Some("example.org"));
}

#[test]
fn there_are_no_files_commands_or_code_loading() {
    for (code, name) in [
        ("io.open('/etc/passwd')", "global io"),
        ("os.execute('id')", "os.execute"),
        ("os.remove('/tmp/x')", "os.remove"),
        ("load('return 1')()", "global load"),
        ("loadfile('/etc/passwd')", "global loadfile"),
        ("dofile('/etc/passwd')", "global dofile"),
        ("debug.getregistry()", "global debug"),
        ("package.loadlib('x', 'y')", "global package"),
        ("require 'socket'", "require 'socket'"),
        ("getmetatable('')", "global getmetatable"),
        (
            "kumo.http.build_client{}:post('http://192.0.2.1/'):send()",
            "an HTTP request",
        ),
        ("require('redis').open{}:query('DEL', 'x')", "redis DEL"),
        ("kumo.spawn_task {}", "kumo.spawn_task"),
        ("msg:save()", "msg:save"),
    ] {
        let s = run(code);
        assert_eq!(s.decision, Decision::Unknown, "{code}");
        assert_eq!(s.unknown, [name], "{code}");
        assert!(why(&s).contains(name), "{}", why(&s));
        let hidden = run(&format!("pcall(function() {code} end)"));
        assert_eq!(hidden.unknown, [name], "a pcall hides nothing");
    }
}

#[test]
fn the_environment_is_not_told() {
    std::env::set_var("IRIS_SIMULATOR_TEST", "secret");
    let s = run("kumo.reject(550, os.getenv('IRIS_SIMULATOR_TEST'))");
    assert_eq!(s.text.as_deref(), Some("simulated"));
    assert_eq!(run("string.dump(print)").decision, Decision::Unknown);
}

#[test]
fn endless_loops_end() {
    for code in [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
        "local function f() return f() end f()",
    ] {
        let start = Instant::now();
        let s = run(code);
        assert_eq!(s.decision, Decision::Unknown);
        assert!(why(&s).contains("after 2 seconds"), "{}", why(&s));
        assert!(start.elapsed() < Duration::from_secs(4), "{code}");
    }
}

#[test]
fn memory_is_limited() {
    for code in [
        "local t = {} while true do t[#t + 1] = ('x'):rep(1000) .. #t end",
        "local s = ('x'):rep(1000000000)",
    ] {
        let s = run(code);
        assert_ne!(s.decision, Decision::Accepted, "{code}: {s:?}");
        assert!(why(&s).to_lowercase().contains("memory"), "{}", why(&s));
    }
}

#[test]
fn a_failing_policy_answers_as_kumod_does() {
    let s = run("local x = nil; x.y = 1");
    assert_eq!((s.decision, s.code), (Decision::Refused, Some(421)));
    assert!(why(&s).contains("The policy fails"), "{}", why(&s));
    let broken = simulate(
        "this is not Lua",
        &SimulatedMessage {
            recipient: "b@example.org".into(),
            ..Default::default()
        },
        &Facts::default(),
    )
    .unwrap();
    assert_eq!(broken.decision, Decision::Unknown);
    assert!(why(&broken).contains("cannot be loaded"));
}
