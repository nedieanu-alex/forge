//! Live smoke tests against the engine CLIs installed and signed in on this PC.
//! `#[ignore]`: they cost tokens and depend on account state. Run explicitly with
//! `cargo nextest run -p forge-engines --run-ignored only live_smoke`.
//! An engine that is not installed is skipped, not failed.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::Duration;

use forge_core::engine::{EngineEvent, EngineKind, ResumeToken, TurnEnd};
use forge_core::hydra::{McpCap, McpScope};
use forge_engines::backend::{
    EngineBackend, McpAttach, TimeoutPolicy, Turn, TurnMode, TurnRequest,
};
use forge_engines::cli_backend::CliBackend;
use forge_engines::detect::CliDetector;
use forge_engines::registry::CliRegistry;
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

/// The cheapest model measured per engine in `docs/plans/M2-engine-cli-notes.md`.
fn cheap_model(kind: EngineKind) -> Option<String> {
    match kind {
        EngineKind::Claude => Some("claude-haiku-4-5-20251001".to_string()),
        EngineKind::Codex => Some("gpt-5.6-luna".to_string()),
        EngineKind::Opencode => Some("opencode/nemotron-3.5-lightning-free".to_string()),
        _ => None,
    }
}

fn project_dir(kind: EngineKind) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-live-{kind:?}"));
    std::fs::create_dir_all(&dir).expect("create project dir");
    dir
}

fn request(kind: EngineKind, prompt: &str, resume: Option<ResumeToken>) -> TurnRequest {
    TurnRequest {
        prompt: prompt.to_string(),
        model: cheap_model(kind),
        resume,
        mode: TurnMode::ReadOnly,
        effort: None,
        mcp: None,
        timeouts: TimeoutPolicy {
            idle: Duration::from_secs(120),
            ceiling: Duration::from_secs(240),
            kill_grace: Duration::from_secs(2),
        },
    }
}

async fn drain(turn: &mut Turn) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Some(event) = turn.next_event().await {
        events.push(event);
    }
    events
}

fn answer(events: &[EngineEvent]) -> String {
    let finals: String = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::TextFinal { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if !finals.is_empty() {
        return finals;
    }
    events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// One fresh turn and one resumed turn on a real engine. Prints a one-line summary
/// per turn for `docs/evidence/M2/live-smoke.txt`.
async fn smoke(kind: EngineKind) {
    let dir = project_dir(kind);
    let project = ProjectDirs::open(&dir).expect("open project");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let registry = CliRegistry::builtin();
    let spec = registry.spec(kind).expect("registry row");
    let Some(detected) = CliDetector::new(fence.clone()).detect_one(spec).await else {
        eprintln!("live_smoke {kind:?}: SKIPPED, not installed");
        return;
    };
    let version = detected.version.clone();
    let backend = CliBackend::new(detected, fence).expect("backend");

    let mut turn = backend
        .start_turn(request(kind, "Reply with exactly: pong", None))
        .await
        .expect("start turn");
    let events = drain(&mut turn).await;
    let end = turn.wait().await.expect("turn end");
    let resume = events.iter().find_map(|e| match e {
        EngineEvent::SessionStarted { resume, .. } => resume.clone(),
        _ => None,
    });
    let text = answer(&events);
    eprintln!(
        "live_smoke {kind:?} ({version}): {} events, answer {text:?}, end {end:?}, resume token {}",
        events.len(),
        if resume.is_some() {
            "captured"
        } else {
            "missing"
        }
    );
    assert!(
        matches!(events.first(), Some(EngineEvent::SessionStarted { .. })),
        "{kind:?}: no session start: {events:?}"
    );
    assert!(
        text.to_lowercase().contains("pong"),
        "{kind:?}: no pong: {events:?}"
    );
    assert_eq!(end, TurnEnd::Completed { exit_code: Some(0) }, "{kind:?}");

    let resume = resume.expect("resume token");
    let mut turn = backend
        .start_turn(request(
            kind,
            "Reply with exactly: pong-again",
            Some(resume),
        ))
        .await
        .expect("start resumed turn");
    let events = drain(&mut turn).await;
    let end = turn.wait().await.expect("resumed turn end");
    let text = answer(&events);
    eprintln!(
        "live_smoke {kind:?} resume: {} events, answer {text:?}, end {end:?}",
        events.len()
    );
    assert!(
        text.to_lowercase().contains("pong-again"),
        "{kind:?}: resumed turn: {events:?}"
    );
    assert_eq!(
        end,
        TurnEnd::Completed { exit_code: Some(0) },
        "{kind:?} resume"
    );
}

/// Copy the test-double MCP server into this test's temporary project so its call log
/// is temporary too. The server writes `<its own exe path>.calls.jsonl`.
fn copy_mcp_stub(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    let source = PathBuf::from(env!("CARGO_BIN_EXE_forge-fake-engine"));
    let exe = dir.join(if cfg!(windows) {
        "forge-mcp-stub.exe"
    } else {
        "forge-mcp-stub"
    });
    std::fs::copy(&source, &exe).expect("copy MCP stub");
    let mut log = exe.clone().into_os_string();
    log.push(".calls.jsonl");
    (exe, PathBuf::from(log))
}

/// Prove the exact claude launch path pre-allows the scoped Forge MCP tool. This costs
/// tokens and is intentionally ignored in normal test runs.
#[tokio::test]
#[ignore = "live: runs the real claude CLI and costs tokens"]
async fn live_claude_lead_can_call_forge_mcp_tool() {
    let kind = EngineKind::Claude;
    let dir = project_dir(kind).join("mcp-lead");
    std::fs::create_dir_all(&dir).expect("create MCP live project");
    let project = ProjectDirs::open(&dir).expect("open project");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let registry = CliRegistry::builtin();
    let spec = registry.spec(kind).expect("registry row");
    let Some(detected) = CliDetector::new(fence.clone()).detect_one(spec).await else {
        eprintln!("live_claude_lead_can_call_forge_mcp_tool: SKIPPED, claude not installed");
        return;
    };
    let backend = CliBackend::new(detected, fence).expect("backend");
    let (stub_exe, stub_log) = copy_mcp_stub(&dir);

    let mut req = request(
        kind,
        "Use the forge MCP server tool named codegraph_explore exactly once, with query \"live probe\". Do not use any other tool. When it returns, reply exactly: done",
        None,
    );
    req.mode = TurnMode::Build;
    req.mcp = Some(McpAttach {
        exe: stub_exe,
        data_dir: dir.clone(),
        cap: McpCap::try_from("0123456789abcdef0123456789abcdef").expect("cap"),
        scope: McpScope::index_only(),
        max_wait_s: 10,
    });

    let mut turn = backend.start_turn(req).await.expect("start claude turn");
    let events = drain(&mut turn).await;
    let end = turn.wait().await.expect("claude turn end");
    assert_eq!(end, TurnEnd::Completed { exit_code: Some(0) });
    let log = std::fs::read_to_string(&stub_log).unwrap_or_else(|err| {
        panic!(
            "claude did not call the pre-allowed MCP tool; log {} unreadable: {err}; events: {events:?}",
            stub_log.display()
        )
    });
    assert!(
        log.contains("\"method\":\"tools/call\"") && log.contains("codegraph_explore"),
        "MCP stub log does not contain a codegraph_explore tools/call: {log}"
    );
}

#[tokio::test]
#[ignore = "live: runs the real claude CLI and costs tokens"]
async fn live_smoke_claude() {
    smoke(EngineKind::Claude).await;
}

#[tokio::test]
#[ignore = "live: runs the real codex CLI and costs tokens"]
async fn live_smoke_codex() {
    smoke(EngineKind::Codex).await;
}

#[tokio::test]
#[ignore = "live: runs the real cursor-agent CLI and costs tokens"]
async fn live_smoke_cursor_agent() {
    smoke(EngineKind::CursorAgent).await;
}

#[tokio::test]
#[ignore = "live: runs the real opencode CLI and costs tokens"]
async fn live_smoke_opencode() {
    smoke(EngineKind::Opencode).await;
}
