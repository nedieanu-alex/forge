//! Process runner behavior tests: pipes, parser event order, stdin, stderr bounds and exit mapping.
#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use forge_core::engine::{EngineErrorKind, EngineEvent, TurnEnd};
use forge_engines::backend::{TimeoutPolicy, Turn};
use forge_engines::registry::{LaunchSpec, StdinPlan};
use forge_engines::runner::ProcessRunner;
use forge_engines::runner_lines::MAX_LINE_BYTES;
use forge_engines::stream_parser::{ParseError, StreamParser};
use forge_paths::fence::ProcessFence;
use forge_paths::os::{self, StdioMode};
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-runner-{name}"));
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

fn launch(args: &[&str], stdin: StdinPlan) -> LaunchSpec {
    LaunchSpec {
        program: PathBuf::from(fake()),
        args: args.iter().map(OsString::from).collect(),
        env: Vec::new(),
        stdin,
    }
}

fn timeouts() -> TimeoutPolicy {
    TimeoutPolicy {
        idle: Duration::from_secs(2),
        ceiling: Duration::from_secs(5),
        kill_grace: Duration::from_millis(50),
    }
}

struct LineParser;

impl StreamParser for LineParser {
    fn feed_line(&mut self, line: &[u8]) -> Result<Vec<EngineEvent>, ParseError> {
        let text = std::str::from_utf8(line)
            .map_err(|_| ParseError::new("invalid utf-8"))?
            .to_string();
        if text == "fatal" {
            return Err(ParseError::new("fatal test line"));
        }
        Ok(vec![EngineEvent::TextDelta { text }])
    }

    fn finish(&mut self) -> Result<Vec<EngineEvent>, ParseError> {
        Ok(Vec::new())
    }
}

fn parser() -> Box<dyn StreamParser> {
    Box::new(LineParser)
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

fn texts(events: &[EngineEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn spawned_process_pipes_are_available_on_both_oses() {
    let dir = scratch("pipes");
    let fence = fence_in(&dir);
    let mut spec = fence.process_spec(fake(), ["--emit", "hello", "--stderr-bytes", "4"]);
    spec.stdin = StdioMode::Pipe;
    spec.stdout = StdioMode::Pipe;
    spec.stderr = StdioMode::Pipe;
    let mut child = os::spawn_in_process_tree(&spec).expect("spawn");
    assert!(child.pid() > 0);
    assert!(child.take_stdin().is_some());
    let mut stdout = child.take_stdout().expect("stdout pipe");
    let mut stderr = child.take_stderr().expect("stderr pipe");
    let mut out = Vec::new();
    let mut err = Vec::new();
    stdout.read_to_end(&mut out).expect("read stdout");
    stderr.read_to_end(&mut err).expect("read stderr");
    let exit = child.wait().expect("wait");
    assert_eq!(exit.code, Some(0));
    assert!(out.windows(5).any(|w| w == b"hello"));
    assert_eq!(err.len(), 4);
}

#[tokio::test]
async fn runner_emits_parser_events_in_order() {
    let dir = scratch("events");
    let runner = ProcessRunner::new(fence_in(&dir));
    let spec = launch(&["--emit", "one\ntwo"], StdinPlan::Null);
    let mut turn = runner
        .run(spec, parser(), timeouts())
        .await
        .expect("start turn");
    let events = drain_events(&mut turn).await;
    assert_eq!(texts(&events), ["one", "two"]);
    assert_eq!(
        events.last(),
        Some(&EngineEvent::Exited {
            outcome: TurnEnd::Completed { exit_code: Some(0) }
        })
    );
    assert_eq!(
        turn.wait().await.expect("completion"),
        TurnEnd::Completed { exit_code: Some(0) }
    );
}

#[tokio::test]
async fn runner_writes_stdin_then_closes_it() {
    let dir = scratch("stdin");
    let runner = ProcessRunner::new(fence_in(&dir));
    let spec = launch(
        &["--echo-stdin"],
        StdinPlan::WriteThenClose(b"hello stdin\n".to_vec()),
    );
    let mut turn = runner
        .run(spec, parser(), timeouts())
        .await
        .expect("start turn");
    let events = drain_events(&mut turn).await;
    assert_eq!(texts(&events), ["hello stdin"]);
    assert_eq!(
        turn.wait().await.expect("completion"),
        TurnEnd::Completed { exit_code: Some(0) }
    );
}

#[tokio::test]
async fn runner_stderr_is_bounded_and_does_not_deadlock() {
    let dir = scratch("stderr");
    let runner = ProcessRunner::new(fence_in(&dir));
    let spec = launch(
        &["--stderr-bytes", "100000", "--emit", "done"],
        StdinPlan::Null,
    );
    let mut turn = runner
        .run(spec, parser(), timeouts())
        .await
        .expect("start turn");
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("runner deadlocked")
        .expect("completion");
    assert_eq!(outcome, TurnEnd::Completed { exit_code: Some(0) });
}

#[tokio::test]
async fn runner_stdout_line_over_8_mib_fails_the_turn() {
    let dir = scratch("long-line");
    let runner = ProcessRunner::new(fence_in(&dir));
    let size = (MAX_LINE_BYTES + 1).to_string();
    let spec = launch(&["--long-line", &size], StdinPlan::Null);
    let mut turn = runner
        .run(spec, parser(), timeouts())
        .await
        .expect("start turn");
    let events = drain_events(&mut turn).await;
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Error {
            kind: EngineErrorKind::StreamTooLarge,
            recoverable: false,
            ..
        }
    )));
    assert_eq!(
        turn.wait().await.expect("completion"),
        TurnEnd::Failed {
            kind: EngineErrorKind::StreamTooLarge
        }
    );
    let exits = events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Exited { .. }))
        .count();
    assert_eq!(exits, 1);
}

#[tokio::test]
async fn nonzero_exit_is_completed_with_code() {
    let dir = scratch("nonzero");
    let runner = ProcessRunner::new(fence_in(&dir));
    let spec = launch(&["--exit-code", "17"], StdinPlan::Null);
    let mut turn = runner
        .run(spec, parser(), timeouts())
        .await
        .expect("start turn");
    let outcome = tokio::time::timeout(Duration::from_secs(3), turn.wait())
        .await
        .expect("completion timeout")
        .expect("completion");
    assert_eq!(
        outcome,
        TurnEnd::Completed {
            exit_code: Some(17)
        }
    );
}
