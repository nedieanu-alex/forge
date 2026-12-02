//! Timeout, interrupt and drop behavior of the process runner.
#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use forge_core::engine::{EngineEvent, TimeoutKind, TurnEnd};
use forge_engines::backend::{TimeoutPolicy, Turn};
use forge_engines::registry::{LaunchSpec, StdinPlan};
use forge_engines::runner::ProcessRunner;
use forge_engines::stream_parser::{ParseError, StreamParser};
use forge_paths::fence::ProcessFence;
use forge_paths::os;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-timeouts-{name}"));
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

fn parser() -> Box<dyn StreamParser> {
    Box::new(NoopParser)
}

fn policy(idle_ms: u64, ceiling_ms: u64) -> TimeoutPolicy {
    TimeoutPolicy {
        idle: Duration::from_millis(idle_ms),
        ceiling: Duration::from_millis(ceiling_ms),
        kill_grace: Duration::from_millis(30),
    }
}

async fn drain_events(turn: &mut Turn) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(3), turn.next_event())
            .await
            .expect("event stream timed out");
        let Some(event) = next else { break };
        events.push(event);
    }
    events
}

fn terminal_count(events: &[EngineEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Exited { .. }))
        .count()
}

async fn run_sleeping(name: &str, idle_ms: u64, ceiling_ms: u64) -> Turn {
    let dir = scratch(name);
    let runner = ProcessRunner::new(fence_in(&dir));
    runner
        .run(
            launch(&["--sleep-ms", "5000"]),
            parser(),
            policy(idle_ms, ceiling_ms),
        )
        .await
        .expect("start turn")
}

#[tokio::test]
async fn idle_timeout_finishes_once() {
    let mut turn = run_sleeping("idle", 80, 5000).await;
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(
        outcome,
        TurnEnd::TimedOut {
            kind: TimeoutKind::Idle
        }
    );
    let events = drain_events(&mut turn).await;
    assert_eq!(terminal_count(&events), 1);
    assert_eq!(events.last(), Some(&EngineEvent::Exited { outcome }));
}

#[tokio::test]
async fn ceiling_timeout_finishes_once() {
    let mut turn = run_sleeping("ceiling", 5000, 80).await;
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(
        outcome,
        TurnEnd::TimedOut {
            kind: TimeoutKind::Ceiling
        }
    );
    let events = drain_events(&mut turn).await;
    assert_eq!(terminal_count(&events), 1);
    assert_eq!(events.last(), Some(&EngineEvent::Exited { outcome }));
}

#[tokio::test]
async fn interrupt_is_idempotent_and_finishes_once() {
    let mut turn = run_sleeping("interrupt", 5000, 5000).await;
    let control = turn.control();
    control.interrupt();
    control.interrupt();
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("turn timed out")
        .expect("completion");
    assert_eq!(outcome, TurnEnd::Interrupted);
    let events = drain_events(&mut turn).await;
    assert_eq!(terminal_count(&events), 1);
    assert_eq!(events.last(), Some(&EngineEvent::Exited { outcome }));
}

#[tokio::test]
async fn runner_drop_terminates_live_tree() {
    let dir = scratch("drop");
    let pid_dir = dir.join("pids");
    let runner = ProcessRunner::new(fence_in(&dir));
    let pid_text = pid_dir.to_string_lossy().into_owned();
    let spec = launch(&["--pid-dir", &pid_text, "--sleep-ms", "5000"]);
    let turn = runner
        .run(spec, parser(), policy(5000, 5000))
        .await
        .expect("start turn");
    let pid_file = pid_dir.join("parent.pid");
    let start = Instant::now();
    while !pid_file.exists() && start.elapsed() < Duration::from_secs(2) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("parent pid file")
        .trim()
        .parse()
        .expect("pid number");
    assert!(os::process_alive(pid));
    drop(turn);

    let start = Instant::now();
    while os::process_alive(pid) && start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!os::process_alive(pid), "pid {pid} survived turn drop");
}
