//! Cross-process tests of the headless subcommands. They run the built `forge` exe with
//! `daemon`, `ping` and `doctor` only, never the window. Every test that starts a daemon holds a
//! [`Daemon`] guard that stops it (and kills it by pid if it will not stop).
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

fn forge() -> &'static str {
    env!("CARGO_BIN_EXE_forge")
}

/// A fresh, empty data folder under the cargo target tmp dir.
fn fresh_data_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("dcli")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create data dir");
    dir
}

/// Run `forge <args> --data-dir <dir>` and wait for it, failing the test if it hangs.
/// A hang here is exactly what an inherited stdout handle in a spawned daemon would cause.
fn run(dir: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(forge());
    cmd.args(args).arg("--data-dir").arg(dir);
    forge_paths::os::hide_child_console(&mut cmd);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(cmd.output());
    });
    rx.recv_timeout(Duration::from_secs(30))
        .expect("forge did not return within 30 s (inherited handle?)")
        .expect("run forge")
}

fn stdout_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().last().expect("one line of output");
    serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {text:?}"))
}

/// Stops the daemon of one data folder when the test ends, pass or fail.
struct Daemon {
    dir: PathBuf,
    pid: Option<u32>,
}

impl Daemon {
    fn new(dir: &Path) -> Self {
        Daemon {
            dir: dir.to_path_buf(),
            pid: None,
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let mut cmd = Command::new(forge());
        cmd.args(["daemon", "--stop", "--data-dir"]).arg(&self.dir);
        forge_paths::os::hide_child_console(&mut cmd);
        let _ = cmd.output();
        if let Some(pid) = self.pid {
            kill(pid);
        }
    }
}

#[cfg(windows)]
fn kill(pid: u32) {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/F", "/PID", &pid.to_string()]);
    forge_paths::os::hide_child_console(&mut cmd);
    let _ = cmd.output();
}

#[cfg(not(windows))]
fn kill(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
}

#[test]
fn ping_spawns_daemon_and_round_trips() {
    let dir = fresh_data_dir("ping_spawn");
    let mut guard = Daemon::new(&dir);
    let out = run(&dir, &["ping", "--spawn", "--publish", "hello"]);
    assert!(
        out.status.success(),
        "ping failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reply = stdout_json(&out);
    let pid = reply["pid"].as_u64().expect("pid") as u32;
    guard.pid = Some(pid);
    assert!(pid > 0);
    assert!(reply["seq"].is_u64(), "published seq: {reply}");
    assert_eq!(reply["replayed"], serde_json::json!([]));
    assert!(
        dir.join("forge.db").is_file(),
        "the daemon created the database"
    );
}

#[test]
fn daemon_survives_spawner_exit() {
    let dir = fresh_data_dir("survive");
    let mut guard = Daemon::new(&dir);
    // The first ping process has exited by the time `run` returns.
    let first = stdout_json(&run(&dir, &["ping", "--spawn", "--publish", "first"]));
    let pid = first["pid"].as_u64().expect("pid") as u32;
    guard.pid = Some(pid);
    let seq = first["seq"].as_u64().expect("seq");
    // A second process, no spawning: the same daemon answers and replays the first event.
    let second = run(&dir, &["ping", "--publish", "second"]);
    assert!(second.status.success(), "second ping: {second:?}");
    let second = stdout_json(&second);
    assert_eq!(second["pid"].as_u64(), Some(u64::from(pid)), "same daemon");
    assert_eq!(second["replayed"], serde_json::json!([seq]));
    assert!(second["seq"].as_u64().expect("seq") > seq);
}

#[test]
fn stop_waits_for_the_daemon_process_while_another_client_is_connected() {
    let dir = fresh_data_dir("stop_busy");
    let mut guard = Daemon::new(&dir);
    let first = stdout_json(&run(&dir, &["ping", "--spawn"]));
    let pid = first["pid"].as_u64().expect("pid") as u32;
    guard.pid = Some(pid);
    let data = forge_paths::DataDir::from_flag(&dir).expect("data dir");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let second = rt
        .block_on(forge_daemon::client::Client::connect(&data, "second"))
        .expect("second client");
    let out = run(&dir, &["daemon", "--stop"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        !forge_paths::os::process_alive(pid),
        "daemon {pid} still running after --stop returned"
    );
    drop(second);
}

#[test]
fn ping_spawn_right_after_stop_starts_a_new_daemon() {
    let dir = fresh_data_dir("stop_then_spawn");
    let mut guard = Daemon::new(&dir);
    let first = stdout_json(&run(&dir, &["ping", "--spawn"]));
    let old = first["pid"].as_u64().expect("pid") as u32;
    guard.pid = Some(old);
    let stop = run(&dir, &["daemon", "--stop"]);
    assert!(stop.status.success(), "{stop:?}");
    let again = run(&dir, &["ping", "--spawn"]);
    assert!(
        again.status.success(),
        "ping after stop: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    let new = stdout_json(&again)["pid"].as_u64().expect("pid") as u32;
    guard.pid = Some(new);
    assert_ne!(new, old);
}

#[test]
fn ping_without_spawn_fails_when_no_daemon_runs() {
    let dir = fresh_data_dir("ping_nodaemon");
    let out = run(&dir, &["ping"]);
    assert!(!out.status.success());
}

#[test]
fn daemon_stop_without_a_daemon_is_fine() {
    let dir = fresh_data_dir("stop_none");
    let out = run(&dir, &["daemon", "--stop"]);
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn doctor_json_reports_paths_ipc_store() {
    let dir = fresh_data_dir("doctor");
    let mut guard = Daemon::new(&dir);

    // Daemon down: ipc "not running", exit 1, no database was created by doctor.
    let down = run(&dir, &["doctor", "--json"]);
    assert_eq!(down.status.code(), Some(1), "{down:?}");
    let report: Value = serde_json::from_slice(&down.stdout).expect("doctor json");
    assert_eq!(report["ipc"]["state"], "not running");
    assert_eq!(report["paths"]["source"], "flag");
    assert_eq!(report["store"]["exists"], false);
    assert!(
        !dir.join("forge.db").exists(),
        "doctor never creates the db"
    );

    // Daemon up: everything ok, exit 0.
    let pid = stdout_json(&run(&dir, &["ping", "--spawn"]))["pid"]
        .as_u64()
        .expect("pid") as u32;
    guard.pid = Some(pid);
    let up = run(&dir, &["doctor", "--json"]);
    assert_eq!(up.status.code(), Some(0), "{up:?}");
    let report: Value = serde_json::from_slice(&up.stdout).expect("doctor json");
    assert_eq!(report["ipc"]["state"], "running");
    assert_eq!(report["ipc"]["pid"].as_u64(), Some(u64::from(pid)));
    assert_eq!(report["store"]["exists"], true);
    assert_eq!(report["store"]["journal_mode"], "wal");
    assert_eq!(report["store"]["quick_check_ok"], true);
    assert_eq!(
        report["store"]["schema_version"], report["store"]["supported"],
        "database is on the latest schema"
    );

    // Plain text output says the same.
    let text = run(&dir, &["doctor"]);
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(text.contains("daemon        running"), "{text}");
    assert!(text.contains("result: ok"), "{text}");

    // --stop makes the daemon go away and doctor notices.
    let stop = run(&dir, &["daemon", "--stop"]);
    assert!(stop.status.success(), "{stop:?}");
    let after = run(&dir, &["doctor", "--json"]);
    let report: Value = serde_json::from_slice(&after.stdout).expect("doctor json");
    assert_eq!(report["ipc"]["state"], "not running");
}

/// No flag and no pointer file: headless commands fail with a message, they never ask.
#[test]
fn doctor_without_a_data_folder_fails_and_never_prompts() {
    let exe_dir = Path::new(forge()).parent().expect("exe dir");
    if exe_dir.join("forge-data-dir.txt").exists() {
        return; // a developer's pointer file is there; this case cannot be tested here
    }
    let mut cmd = Command::new(forge());
    cmd.arg("doctor");
    forge_paths::os::hide_child_console(&mut cmd);
    let out = cmd.output().expect("run doctor");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no data folder"),
        "{out:?}"
    );
}
