//! Spec 022 — KumoMTA on this host, and its restart through a socket.
#![allow(clippy::unwrap_used)]

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use iris_core::node_services::{PolicyUse, RestartWay};
use iris_mta::inspect::{mentions, outdated, policy_of, restart_way, running, uses, write_problem};
use iris_mta::{Hook, LiveKumoMta, MtaAdapter, MtaCommand};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixListener;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("iris-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_process_and_its_policy() {
    let proc = folder("proc");
    let me = [std::fs::metadata(&proc).unwrap().uid()];
    let process = |id: &str, line: &str| {
        std::fs::create_dir_all(proc.join(id)).unwrap();
        std::fs::write(proc.join(id).join("cmdline"), line).unwrap();
    };
    process("7", "/usr/bin/vim\0kumod\0");
    process("self", "/opt/kumomta/sbin/kumod\0");
    assert_eq!(running(&proc, &me), None);
    process(
        "8",
        "/opt/kumomta/sbin/kumod\0--policy\0/x/init.lua\0--user\0kumod\0",
    );
    assert_eq!(policy_of(&running(&proc, &me).unwrap().args), "/x/init.lua");
    assert_eq!(running(&proc, &me).unwrap().started, None);
    // Of this test, which has just started.
    let own = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields = own.rsplit_once(')').unwrap().1;
    std::fs::write(proc.join("8/stat"), format!("8 (ku) mod){fields}")).unwrap();
    let started = running(&proc, &me).unwrap().started.unwrap();
    let age = SystemTime::now().duration_since(started).unwrap();
    assert!(age < Duration::from_secs(60), "{age:?}");
    let file = proc.join("8/stat").display().to_string();
    assert!(outdated(started, &[String::new(), file.clone()]));
    let later = SystemTime::now() + Duration::from_secs(9);
    assert!(!outdated(later, &[file, "/missing".into()]));
    assert_eq!(running(&proc, &[me[0] + 1]), None, "of another user");
    let args = |line: &str| line.split(' ').map(Into::into).collect::<Vec<String>>();
    assert_eq!(policy_of(&args("kumod --policy=/y.lua")), "/y.lua");
    assert!(policy_of(&args("kumod")).ends_with("/policy/init.lua"));
    std::fs::remove_dir_all(proc).unwrap();
}

#[test]
fn which_policy_is_used() {
    let dir = folder("policy");
    let path = |name: &str| dir.join(name).display().to_string();
    let generated = path("iris_generated.lua");
    // Also before it exists.
    assert_eq!(uses(&generated, &generated), PolicyUse::Iris);
    std::fs::write(
        path("init.lua"),
        "-- not iris_generated.lua\nkumo.on('init')",
    )
    .unwrap();
    assert_eq!(uses(&path("init.lua"), &generated), PolicyUse::Other);
    std::fs::write(path("init.lua"), format!("dofile('{generated}')")).unwrap();
    assert_eq!(uses(&path("init.lua"), &generated), PolicyUse::Iris);
    assert_eq!(uses(&path("missing.lua"), &generated), PolicyUse::Unknown);
    assert_eq!(uses("/dev/zero", &generated), PolicyUse::Unknown);
    assert!(mentions("require 'iris_generated'", &generated));

    assert_eq!(write_problem(&generated), None);
    assert_eq!(write_problem(&path("new/x.lua")), None);
    assert!(write_problem("/proc/x.lua").is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ways_to_restart() {
    let systemctl = "/usr/bin/systemctl restart kumomta";
    assert_eq!(restart_way("", " ", false, true), RestartWay::Missing);
    assert_eq!(
        restart_way("", systemctl, false, false),
        RestartWay::NeedsRights
    );
    assert_eq!(restart_way("", systemctl, false, true), RestartWay::Ready);
    assert_eq!(restart_way("", systemctl, true, false), RestartWay::Ready);
    assert_eq!(restart_way("http://x", "", false, false), RestartWay::Ready);
    assert_eq!(restart_way("", "touch /x", false, false), RestartWay::Ready);
}

#[tokio::test]
async fn the_socket_comes_before_the_command_and_its_failure_is_told() {
    let dir = folder("socket");
    let socket = dir.join("restart.sock");
    let ran = dir.join("ran");
    let command = format!("touch {}", ran.display());
    let hook = Hook {
        url: String::new(),
        command,
    };
    let mta =
        LiveKumoMta::new(dir.join("x.lua"), Hook::default(), hook).with_restart_socket(&socket);
    mta.execute(MtaCommand::RestartService).await.unwrap();
    assert!(ran.exists(), "without the socket the command is used");
    std::fs::remove_file(&ran).unwrap();

    let listener = UnixListener::bind(&socket).unwrap();
    let answers = ["ok\n", "Job for kumomta.service failed\n", ""];
    let serve = tokio::spawn(async move {
        for answer in answers {
            let (mut stream, _) = listener.accept().await.unwrap();
            stream.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    assert!(mta.execute(MtaCommand::RestartService).await.is_ok());
    let failed = mta.execute(MtaCommand::RestartService).await.unwrap_err();
    assert!(failed.message.contains("Job for kumomta.service failed"));
    let busy = mta.execute(MtaCommand::RestartService).await.unwrap_err();
    assert!(busy.message.contains("another restart"));
    assert!(!ran.exists());
    serve.await.unwrap();

    assert!(mta.needs_restart(), "there was no policy yet");
    std::fs::write(dir.join("x.lua"), "").unwrap();
    assert!(!mta.needs_restart());
    std::fs::remove_file(dir.join("x.lua")).unwrap();

    let state = mta.state().await;
    assert!(!state.stub && !state.config_present);
    assert_eq!(state.restart, RestartWay::Ready);
    std::fs::remove_dir_all(dir).unwrap();
}
