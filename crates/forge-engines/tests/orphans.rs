//! Process-tree cleanup tests with a fake engine, its child and its grandchild.
#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use forge_core::engine::{EngineEvent, TurnEnd};
use forge_engines::backend::{TimeoutPolicy, Turn};
use forge_engines::registry::{LaunchSpec, StdinPlan};
use forge_engines::runner::ProcessRunner;
use forge_engines::stream_parser::{ParseError, StreamParser};
use forge_paths::fence::ProcessFence;
use forge_paths::os;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-orphans-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn fence_in(dir: &Path) -> ProcessFence {
    let project = ProjectDirs::open(dir).expect("open project");
    ProcessFence::for_project_with(&project, &|_| None).expect("fence")
}

fn fake() -> &'static str {
    env!("CARGO_BIN_EXE_forge-fake-engine")
}

fn launch(args: &[&str]) -> LaunchSpec {
    LaunchSpec {
        program: PathBuf::from(fake()),
        args: args.iter().map(OsString::from).collect(),
        env: Vec::new(),
        stdin: StdinPlan::Null,
    }
}

struct NoopParser;

impl StreamParser for NoopParser {
    fn feed_line(&mut self, line: &[u8]) -> Result<Vec<EngineEvent>, ParseError> {
        if std::str::from_utf8(line).is_err() {
            return Err(ParseError::new("invalid utf-8"));
        }
        Ok(Vec::new())
    }

    fn finish(&mut self) -> Result<Vec<EngineEvent>, ParseError> {
        Ok(Vec::new())
    }
}

fn policy() -> TimeoutPolicy {
    TimeoutPolicy {
        idle: Duration::from_secs(5),
        ceiling: Duration::from_secs(10),
        kill_grace: Duration::from_millis(30),
    }
}

fn pid_file(dir: &Path, role: &str) -> PathBuf {
    dir.join("pids").join(format!("{role}.pid"))
}

async fn wait_for_file(path: &Path) {
    let start = Instant::now();
    while !path.exists() && start.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(path.exists(), "missing file {}", path.display());
}

fn read_pid(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .expect("read pid")
        .trim()
        .parse()
        .expect("pid number")
}

async fn assert_dead(pid: u32, label: &str) {
    let start = Instant::now();
    while os::process_alive(pid) && start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!os::process_alive(pid), "{label} pid {pid} is still alive");
}

fn tree_spec(dir: &Path, extra: &[&str]) -> LaunchSpec {
    let pid_dir = dir.join("pids");
    let pid_text = pid_dir.to_string_lossy().into_owned();
    let mut args = vec!["--child", "--grandchild", "--pid-dir", pid_text.as_str()];
    args.extend(extra.iter().copied());
    launch(&args)
}

async fn start_tree(dir: &Path, extra: &[&str]) -> Turn {
    let runner = ProcessRunner::new(fence_in(dir));
    runner
        .run(tree_spec(dir, extra), Box::new(NoopParser), policy())
        .await
        .expect("start turn")
}

#[tokio::test]
async fn interrupt_leaves_no_orphan_processes() {
    let dir = scratch("interrupt");
    let mut turn = start_tree(&dir, &["--sleep-ms", "10000"]).await;
    for role in ["parent", "child", "grandchild"] {
        wait_for_file(&pid_file(&dir, role)).await;
    }
    let parent = read_pid(&pid_file(&dir, "parent"));
    let child = read_pid(&pid_file(&dir, "child"));
    let grandchild = read_pid(&pid_file(&dir, "grandchild"));
    assert!(os::process_alive(parent));
    assert!(os::process_alive(child));
    assert!(os::process_alive(grandchild));

    turn.control().interrupt();
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(outcome, TurnEnd::Interrupted);
    assert_dead(parent, "parent").await;
    assert_dead(child, "child").await;
    assert_dead(grandchild, "grandchild").await;
}

#[tokio::test]
async fn normal_exit_kills_leftover_grandchild() {
    let dir = scratch("normal-exit");
    let mut turn = start_tree(&dir, &["--sleep-ms", "10000", "--parent-sleep-ms", "300"]).await;
    for role in ["child", "grandchild"] {
        wait_for_file(&pid_file(&dir, role)).await;
    }
    let child = read_pid(&pid_file(&dir, "child"));
    let grandchild = read_pid(&pid_file(&dir, "grandchild"));
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(outcome, TurnEnd::Completed { exit_code: Some(0) });
    assert_dead(child, "child").await;
    assert_dead(grandchild, "grandchild").await;
}

#[tokio::test]
async fn faked_engine_grandchild_console_is_not_visible() {
    let dir = scratch("console");
    let state_base = dir.join("console-state.txt");
    let state_text = state_base.to_string_lossy().into_owned();
    let mut turn = start_tree(
        &dir,
        &["--sleep-ms", "500", "--console-state", state_text.as_str()],
    )
    .await;
    let grandchild_state = PathBuf::from(format!("{}.grandchild", state_base.display()));
    wait_for_file(&grandchild_state).await;
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(outcome, TurnEnd::Completed { exit_code: Some(0) });
    let state = std::fs::read_to_string(&grandchild_state).expect("console state");
    assert!(
        state == "absent" || state == "hidden",
        "grandchild console was {state}"
    );
}
