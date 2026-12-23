//! Behavioral e2e harness library (spec 005). Holds the provider abstraction, scenario
//! registry, and observation/DKIM/diagnostics helpers. The `standalone` and `cluster` test
//! binaries call [`run_pass`]; everything here is unit-testable without live infra.

pub mod diag;
pub mod dkim;
pub mod observe;
pub mod provider;
pub mod registry;
pub mod scenarios;

use std::sync::Arc;

use libtest_mimic::{Arguments, Failed, Trial};

use provider::EnvironmentProvider;
use registry::{select, validate_registry, Pass, Selection};

/// Choose the provider from `E2E_PROVIDER` (default: the infra-free stub, so a plain
/// `cargo test` needs no Docker or KVMs).
pub fn select_provider(pass: Pass) -> Arc<dyn EnvironmentProvider> {
    match std::env::var("E2E_PROVIDER").as_deref() {
        Ok("compose") => {
            Arc::new(provider::compose::ComposeProvider::new(pass).expect("ComposeProvider::new"))
        }
        Ok("ssh") => Arc::new(provider::ssh::SshProvider::new(pass).expect("SshProvider::new")),
        _ => Arc::new(provider::stub::StubProvider::new()),
    }
}

/// Build trials for one pass against the active provider and run them via libtest-mimic.
/// Scenarios whose capabilities are absent are marked ignored (skipped), never failed.
pub fn run_pass(pass: Pass) -> ! {
    let mut args = Arguments::from_args();
    let scenarios = scenarios::all();
    if let Err(e) = validate_registry(&scenarios) {
        eprintln!("scenario registry invalid: {e}");
        std::process::exit(2);
    }

    let provider = select_provider(pass);
    let caps = provider.capabilities();
    // A provider with live capabilities drives one shared environment: run serially and
    // bring the stack up/down around the trials.
    let live = !caps.is_empty();
    if live && args.test_threads.is_none() {
        args.test_threads = Some(1);
    }
    if live {
        if let Err(e) = provider.up() {
            eprintln!("provider up failed: {e}");
            std::process::exit(2);
        }
    }

    let mut trials = Vec::new();
    for s in scenarios.into_iter().filter(|s| s.tags.pass == pass) {
        let selection = select(&caps, &s);
        let kind = s.tags.tokens().join(",");
        let p = provider.clone();
        let runf = s.run;
        let sid = s.id;
        let mut trial = Trial::test(s.id, move || {
            runf(&*p).map_err(|e| {
                // On a behavioral failure, attach a diagnostic bundle (loaded policy, kumod
                // log, metrics; secrets redacted) so the failure is self-diagnosing (FR-031).
                let mut msg = format!("{e:#}");
                if let Some(bundle) = p.capture_diagnostics(sid) {
                    msg.push_str("\n\n");
                    msg.push_str(&bundle);
                }
                Failed::from(msg)
            })
        })
        .with_kind(kind);
        if matches!(selection, Selection::Skipped(_)) {
            trial = trial.with_ignored_flag(true);
        }
        trials.push(trial);
    }

    let conclusion = libtest_mimic::run(&args, trials);
    if live {
        let _ = provider.down();
    }
    conclusion.exit();
}
