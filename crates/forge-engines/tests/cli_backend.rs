//! CLI backend composition tests: registry, parser and runner joined behind
//! `EngineBackend`, driven by the fake engine instead of a real CLI.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use forge_core::engine::{EngineEvent, EngineKind, ResumeToken, TurnEnd};
use forge_engines::backend::{EngineBackend, TimeoutPolicy, Turn, TurnMode, TurnRequest};
use forge_engines::cli_backend::CliBackend;
use forge_engines::detect::DetectedCli;
use forge_engines::registry::{
    CliRegistry, CliSpec, ModeArgs, NonInteractiveMode, PlanUsageMode, PromptMode, ResumeMode,
    StreamFormat,
};
use forge_engines::resolve::ResolvedProgram;
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn fence_in(dir: &Path) -> ProcessFence {
    let project = ProjectDirs::open(dir).expect("open project");
    ProcessFence::for_project_with(&project, &|_| None).expect("fence")
}

/// Registry args are `&'static`; tests leak the few runtime paths they need.
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn claude_ping_fixture() -> &'static str {
    leak(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude/ping.ndjson")
            .to_string_lossy()
            .into_owned(),
    )
}

/// The claude row, pointed at the fake engine: it replays the recorded claude stream,
/// echoes the stdin prompt, and on resume writes pid files into the token's folder.
fn fake_claude_registry() -> CliRegistry {
    let capabilities = CliRegistry::builtin()
        .spec(EngineKind::Claude)
        .expect("claude row")
        .capabilities;
    let fixture = claude_ping_fixture();
    let fresh: &'static [&'static str] = Box::leak(Box::new(["--emit", fixture, "--echo-stdin"]));
    let resume: &'static [&'static str] =
        Box::leak(Box::new(["--emit", fixture, "--pid-dir", "{resume}"]));
    CliRegistry::from_specs([CliSpec {
        kind: EngineKind::Claude,
        command: "forge-fake-engine",
        capabilities,
        version_args: &["--version"],
        noninteractive: NonInteractiveMode::EngineArgs(fresh),
        prompt: PromptMode::Stdin {
            close_after_write: true,
        },
        resume: ResumeMode::EngineArgs(resume),
        stream: StreamFormat::Ndjson,
        mode_args: ModeArgs {
            read_only: &[],
            build: &[],
        },
        model_args: &[],
        effort_args: &[],
        extra_env: &[],
        mcp: forge_engines::backend::McpMode::Unsupported,
        plan_usage: PlanUsageMode::Unsupported,
    }])
}

fn fake_detected() -> DetectedCli {
    DetectedCli {
        kind: EngineKind::Claude,
        command: "forge-fake-engine",
        program: ResolvedProgram::Native {
            executable: PathBuf::from(env!("CARGO_BIN_EXE_forge-fake-engine")),
        },
        version: "fake".to_string(),
        detected_at_ms: 0,
    }
}

fn request(prompt: &str, resume: Option<ResumeToken>) -> TurnRequest {
    TurnRequest {
        prompt: prompt.to_string(),
        model: None,
        resume,
        mode: TurnMode::ReadOnly,
        effort: None,
        mcp: None,
        timeouts: TimeoutPolicy {
            idle: Duration::from_secs(10),
            ceiling: Duration::from_secs(20),
            kill_grace: Duration::from_millis(200),
        },
        acp: None,
    }
}

async fn drain(turn: &mut Turn) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(10), turn.next_event())
            .await
            .expect("event stream timed out");
        let Some(event) = next else { break };
        events.push(event);
    }
    events
}

#[tokio::test]
async fn cli_backend_uses_registry_parser_and_runner() {
    let dir = scratch("compose");
    let backend: Box<dyn EngineBackend> = Box::new(
        CliBackend::with_registry(fake_claude_registry(), fake_detected(), fence_in(&dir))
            .expect("backend"),
    );
    assert_eq!(backend.kind(), EngineKind::Claude);
    assert_eq!(backend.read_plan_usage().await.expect("plan usage"), None);

    // The prompt goes through stdin; the fake engine echoes it back as a stream line,
    // so its text arriving as an event proves registry -> runner -> parser end to end.
    let echoed =
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"echoed prompt"}]}}"#;
    let mut turn = backend
        .start_turn(request(echoed, None))
        .await
        .expect("start turn");
    let events = drain(&mut turn).await;
    let end = turn.wait().await.expect("turn end");

    assert!(
        matches!(events.first(), Some(EngineEvent::SessionStarted { .. })),
        "first event is the recorded session start: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EngineEvent::Usage { .. }))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, EngineEvent::TextFinal { text } if text == "echoed prompt")),
        "stdin prompt reached the engine: {events:?}"
    );
    let exits = events
        .iter()
        .filter(|e| matches!(e, EngineEvent::Exited { .. }))
        .count();
    assert_eq!(exits, 1, "exactly one terminal event");
    assert_eq!(end, TurnEnd::Completed { exit_code: Some(0) });
}

#[tokio::test]
async fn cli_backend_resume_passes_token_to_engine() {
    let dir = scratch("resume");
    let token_dir = dir.join("resume-token");
    let backend =
        CliBackend::with_registry(fake_claude_registry(), fake_detected(), fence_in(&dir))
            .expect("backend");

    let token = ResumeToken::new(token_dir.to_string_lossy().into_owned());
    let mut turn = backend
        .start_turn(request("again", Some(token)))
        .await
        .expect("start resumed turn");
    let _ = drain(&mut turn).await;
    let end = turn.wait().await.expect("turn end");

    assert_eq!(end, TurnEnd::Completed { exit_code: Some(0) });
    assert!(
        token_dir.join("parent.pid").is_file(),
        "the resume token reached the engine's argv"
    );
}

#[test]
fn cli_backend_refuses_engines_without_a_cli_parser() {
    let dir = scratch("refuse");
    let mut detected = fake_detected();
    detected.kind = EngineKind::Ollama;
    assert!(CliBackend::new(detected, fence_in(&dir)).is_err());
}
