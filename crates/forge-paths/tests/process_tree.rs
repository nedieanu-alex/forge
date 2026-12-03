//! Behavioral tests for contained process trees.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use forge_paths::fence::ProcessFence;
use forge_paths::os::{
    StdioMode, TerminalPtySize, process_alive, spawn_in_process_tree, spawn_in_terminal_pty,
};
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-process-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn fence_in(dir: &Path) -> ProcessFence {
    let project = ProjectDirs::open(dir).expect("open");
    ProcessFence::for_project_with(&project, &|_| None).expect("fence")
}

fn helper() -> &'static str {
    env!("CARGO_BIN_EXE_forge-process-test")
}

fn probe() -> &'static str {
    env!("CARGO_BIN_EXE_forge-console-probe")
}

fn spec(dir: &Path, args: &[&str]) -> forge_paths::os::ProcessSpec {
    let fence = fence_in(dir);
    let args = args.iter().map(OsString::from).collect::<Vec<_>>();
    fence.process_spec(helper(), args)
}

fn null_stdio(spec: &mut forge_paths::os::ProcessSpec) {
    spec.stdin = StdioMode::Null;
    spec.stdout = StdioMode::Null;
    spec.stderr = StdioMode::Null;
}

fn wait_for(mut ready: impl FnMut() -> bool, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if ready() {
            return true;
        }
        sleep(Duration::from_millis(20));
    }
    ready()
}

fn wait_for_file(path: &Path) -> bool {
    wait_for(|| path.is_file(), Duration::from_secs(2))
}

fn wait_until_dead(pid: u32) -> bool {
    wait_for(|| !process_alive(pid), Duration::from_secs(5))
}

#[test]
fn contained_child_pipes_roundtrip() {
    let dir = scratch("pipes");
    let process_spec = spec(&dir, &["cat"]);
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn cat");
    let mut stdin = child.take_stdin().expect("stdin pipe");
    stdin.write_all(b"ping\x7f").expect("write stdin");
    drop(stdin);

    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = Vec::new();
    stdout.read_to_end(&mut text).expect("read stdout");
    assert_eq!(text, b"ping\x7f");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(0));
}

#[test]
fn terminate_tree_kills_grandchild() {
    let dir = scratch("terminate-grandchild");
    let pid_file = dir.join("grandchild.pid");
    let mut process_spec = spec(
        &dir,
        &["spawn-sleep", pid_file.to_str().expect("utf8 path")],
    );
    null_stdio(&mut process_spec);
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn parent");
    assert!(wait_for_file(&pid_file), "grandchild pid file appeared");
    let grandchild: u32 = std::fs::read_to_string(&pid_file)
        .expect("read pid")
        .trim()
        .parse()
        .expect("numeric pid");
    assert!(process_alive(grandchild));

    child
        .terminate_tree(Duration::from_millis(200))
        .expect("terminate tree");
    let _ = child.wait().expect("wait after terminate");
    assert!(wait_until_dead(grandchild), "grandchild {grandchild} died");
}

#[test]
fn drop_kills_tree() {
    let dir = scratch("drop-tree");
    let pid_file = dir.join("grandchild.pid");
    let mut process_spec = spec(
        &dir,
        &["spawn-sleep", pid_file.to_str().expect("utf8 path")],
    );
    null_stdio(&mut process_spec);
    let child = spawn_in_process_tree(&process_spec).expect("spawn parent");
    assert!(wait_for_file(&pid_file), "grandchild pid file appeared");
    let grandchild: u32 = std::fs::read_to_string(&pid_file)
        .expect("read pid")
        .trim()
        .parse()
        .expect("numeric pid");
    drop(child);
    assert!(wait_until_dead(grandchild), "grandchild {grandchild} died");
}

#[test]
fn terminal_spawn_contains_immediate_grandchild_from_creation() {
    let dir = scratch("terminal-grandchild");
    let pid_file = dir.join("grandchild.pid");
    let process_spec = spec(
        &dir,
        &["spawn-sleep", pid_file.to_str().expect("utf8 path")],
    );
    let spawned = spawn_in_terminal_pty(&process_spec, TerminalPtySize { rows: 24, cols: 80 })
        .expect("spawn terminal parent");
    let (mut master, _child, mut tree) = spawned.into_parts();
    let mut reader = master.try_clone_reader().expect("terminal reader");
    let (query_tx, query_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut query = [0u8; 4];
        query_tx.send(reader.read_exact(&mut query)).ok();
    });
    query_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("initial cursor query")
        .expect("read initial cursor query");
    let mut writer = master.take_writer().expect("terminal writer");
    writer
        .write_all(b"[1;1R")
        .expect("answer initial cursor query");
    #[cfg(windows)]
    assert!(
        tree.active_processes() > 0,
        "terminal shell was not in its job from creation"
    );
    assert!(wait_for_file(&pid_file), "grandchild pid file appeared");
    let grandchild: u32 = std::fs::read_to_string(&pid_file)
        .expect("read pid")
        .trim()
        .parse()
        .expect("numeric pid");
    assert!(process_alive(grandchild));

    tree.terminate_tree(Duration::from_millis(200))
        .expect("terminate terminal tree");
    assert!(
        wait_until_dead(grandchild),
        "terminal grandchild {grandchild} escaped the kill tree"
    );
    drop(master);
}

#[test]
fn terminate_is_idempotent() {
    let dir = scratch("idempotent");
    let mut process_spec = spec(&dir, &["sleep"]);
    null_stdio(&mut process_spec);
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn sleep");
    child
        .terminate_tree(Duration::from_millis(100))
        .expect("first terminate");
    child
        .terminate_tree(Duration::from_millis(100))
        .expect("second terminate");
    let exit = child.wait().expect("wait");
    assert_ne!(exit.code, Some(0));
}

#[test]
fn exit_code_is_reported() {
    let dir = scratch("exit-code");
    let mut process_spec = spec(&dir, &["exit", "42"]);
    null_stdio(&mut process_spec);
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn exit");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(42));
}

#[test]
fn argv_quoting_roundtrip() {
    let dir = scratch("argv");
    let cases = [
        "plain",
        "space here",
        "quote\"inside",
        "trailing\\",
        "backslash-before-quote\\\"",
        "",
        "unicode-雪🙂",
    ];
    let process_spec = spec(
        &dir,
        &std::iter::once("echo-args")
            .chain(cases.iter().copied())
            .collect::<Vec<_>>(),
    );
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn echo-args");
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = String::new();
    stdout.read_to_string(&mut text).expect("read stdout");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(0));

    let mut lines = text.lines();
    let count: usize = lines.next().expect("count").parse().expect("numeric count");
    assert_eq!(count, cases.len());
    let got: Vec<&str> = lines.collect();
    assert_eq!(got, cases);
}

#[test]
fn child_never_sees_a_stale_pwd() {
    // Forge started from Git Bash inherits `PWD`; opencode trusted it and worked in the
    // parent's folder instead of the project. Simulate the inherited value explicitly.
    let dir = scratch("pwd");
    let fence = fence_in(&dir);
    let mut process_spec = fence.process_spec(
        helper(),
        [
            OsString::from("echo-env"),
            OsString::from("PWD"),
            OsString::from("OLDPWD"),
        ],
    );
    process_spec
        .env_overrides
        .push((OsString::from("PWD"), OsString::from("/stale/parent")));
    process_spec
        .env_overrides
        .push((OsString::from("OLDPWD"), OsString::from("/stale/older")));
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn echo-env");
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = String::new();
    stdout.read_to_string(&mut text).expect("read stdout");
    assert_eq!(child.wait().expect("wait").code, Some(0));
    let lines: Vec<&str> = text.lines().collect();
    let expected_pwd = if cfg!(windows) {
        String::new()
    } else {
        process_spec.cwd.to_string_lossy().into_owned()
    };
    assert_eq!(lines, [expected_pwd.as_str(), ""]);
}

#[test]
fn env_block_contains_fenced_temp() {
    let dir = scratch("env");
    let fence = fence_in(&dir);
    let expected_temp = fence
        .vars()
        .iter()
        .find(|(name, _)| *name == "TEMP")
        .map(|(_, path)| path.to_string_lossy().into_owned())
        .expect("fence TEMP");
    let expected_tmp = fence
        .vars()
        .iter()
        .find(|(name, _)| *name == "TMP")
        .map(|(_, path)| path.to_string_lossy().into_owned())
        .expect("fence TMP");
    let process_spec = fence.process_spec(
        helper(),
        [
            OsString::from("echo-env"),
            OsString::from("TEMP"),
            OsString::from("TMP"),
        ],
    );
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn echo-env");
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = String::new();
    stdout.read_to_string(&mut text).expect("read stdout");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(0));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, [expected_temp.as_str(), expected_tmp.as_str()]);
}

#[test]
fn env_removals_hide_inherited_variables_before_overrides() {
    assert!(std::env::var_os("PATH").is_some());
    let dir = scratch("env-remove");
    let mut process_spec = spec(&dir, &["echo-env", "PATH"]);
    process_spec.env_removals.push(OsString::from("PATH"));
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn echo-env");
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = String::new();
    stdout.read_to_string(&mut text).expect("read stdout");
    assert_eq!(child.wait().expect("wait").code, Some(0));
    assert_eq!(text.lines().collect::<Vec<_>>(), [""]);

    process_spec
        .env_overrides
        .push((OsString::from("PATH"), OsString::from("forge-sentinel")));
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn echo-env");
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut text = String::new();
    stdout.read_to_string(&mut text).expect("read stdout");
    assert_eq!(child.wait().expect("wait").code, Some(0));
    assert_eq!(text.lines().collect::<Vec<_>>(), ["forge-sentinel"]);
}

#[test]
fn grandchild_console_is_not_visible() {
    let dir = scratch("grandchild-console");
    let out = dir.join("state.txt");
    let mut process_spec = spec(
        &dir,
        &["spawn-probe", probe(), out.to_str().expect("utf8 path")],
    );
    process_spec.stdin = StdioMode::Null;
    let mut child = spawn_in_process_tree(&process_spec).expect("spawn probe parent");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(0));
    let state = std::fs::read_to_string(&out).expect("probe output");
    assert!(
        state == "absent" || state == "hidden",
        "console was {state}"
    );
}
