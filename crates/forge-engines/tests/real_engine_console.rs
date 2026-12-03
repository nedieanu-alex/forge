//! Real-engine grandchild console test: a real engine CLI runs a shell command that
//! starts a probe, and the probe reports whether it has a visible console window.
//! `#[ignore]`: it costs tokens and depends on account state. Run explicitly with
//! `cargo nextest run -p forge-engines --run-ignored only -E 'test(real_engine)'`.
//!
//! The probe is `forge-fake-engine --console-state`, copied into the turn's project
//! folder so a workspace sandbox lets the engine run it. It writes `absent`, `hidden`
//! or `visible` to `console.txt.parent`. `visible` or a missing file fails the run.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::Duration;

use forge_core::engine::{EngineEvent, EngineKind};
use forge_engines::backend::{EngineBackend, TimeoutPolicy, TurnMode, TurnRequest};
use forge_engines::cli_backend::CliBackend;
use forge_engines::detect::CliDetector;
use forge_engines::registry::{
    CliRegistry, CliSpec, ModeArgs, NonInteractiveMode, PlanUsageMode, PromptMode, ResumeMode,
    StreamFormat,
};
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

fn probe_name() -> &'static str {
    if cfg!(windows) { "probe.exe" } else { "probe" }
}

/// A project folder holding a copy of the probe.
fn project_with_probe(kind: EngineKind) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-console-{kind:?}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create project dir");
    std::fs::copy(
        env!("CARGO_BIN_EXE_forge-fake-engine"),
        dir.join(probe_name()),
    )
    .expect("copy probe");
    dir
}

/// Claude's builtin row cannot run shell tools headlessly (no permission prompt in
/// `-p`), so this test-only row pre-approves them: `Bash`, and `PowerShell`, which is
/// what claude uses on Windows. Product launches never do this.
fn claude_with_bash() -> CliRegistry {
    let builtin = CliRegistry::builtin();
    let row = builtin.spec(EngineKind::Claude).expect("claude row");
    CliRegistry::from_specs([CliSpec {
        kind: EngineKind::Claude,
        command: row.command,
        capabilities: row.capabilities,
        version_args: row.version_args,
        noninteractive: NonInteractiveMode::EngineArgs(&[
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--allowedTools",
            "Bash",
            "PowerShell",
        ]),
        prompt: PromptMode::Argv { flag: None },
        resume: ResumeMode::Unsupported,
        stream: StreamFormat::Ndjson,
        mode_args: ModeArgs {
            read_only: &[],
            build: &[],
        },
        model_args: row.model_args,
        effort_args: &[],
        extra_env: &[],
        mcp: forge_engines::backend::McpMode::Unsupported,
        plan_usage: PlanUsageMode::Unsupported,
    }])
}

async fn probe_console(kind: EngineKind, registry: CliRegistry, model: Option<&str>) {
    let dir = project_with_probe(kind);
    let project = ProjectDirs::open(&dir).expect("open project");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let spec = registry.spec(kind).expect("registry row");
    let Some(detected) = CliDetector::new(fence.clone()).detect_one(spec).await else {
        eprintln!("real_engine_console {kind:?}: SKIPPED, not installed");
        return;
    };
    let backend = CliBackend::with_registry(registry, detected, fence).expect("backend");

    let command = if cfg!(windows) && kind == EngineKind::Codex {
        // codex runs commands through PowerShell on Windows.
        r".\probe.exe --console-state console.txt"
    } else {
        "./probe.exe --console-state console.txt"
    };
    let prompt = format!(
        "Run exactly this shell command once in the current folder, then reply with the \
         single word done: {command}"
    );
    let mut turn = backend
        .start_turn(TurnRequest {
            prompt,
            model: model.map(str::to_string),
            resume: None,
            mode: TurnMode::Build,
            effort: None,
            mcp: None,
            timeouts: TimeoutPolicy {
                idle: Duration::from_secs(120),
                ceiling: Duration::from_secs(300),
                kill_grace: Duration::from_secs(2),
            },
        })
        .await
        .expect("start turn");
    let mut tools = Vec::new();
    while let Some(event) = turn.next_event().await {
        match &event {
            EngineEvent::ToolCallStarted {
                name,
                input_summary,
                ..
            } => {
                eprintln!("  tool {name}: {}", input_summary.as_str());
                tools.push(name.clone());
            }
            EngineEvent::ToolCallEnded {
                output_summary: Some(out),
                ..
            } => eprintln!(
                "    -> {}",
                out.as_str().chars().take(160).collect::<String>()
            ),
            _ => {}
        }
    }
    let end = turn.wait().await.expect("turn end");

    let state = std::fs::read_to_string(dir.join("console.txt.parent"));
    eprintln!("real_engine_console {kind:?}: tools {tools:?}, end {end:?}, probe {state:?}");
    let state = state.expect("the engine did not run the probe");
    assert!(
        state.trim() == "absent" || state.trim() == "hidden",
        "{kind:?}: probe console was {state}"
    );
}

#[tokio::test]
#[ignore = "live: runs the real claude CLI and costs tokens"]
async fn real_engine_tool_grandchild_has_no_visible_console_claude() {
    probe_console(
        EngineKind::Claude,
        claude_with_bash(),
        Some("claude-haiku-4-5-20251001"),
    )
    .await;
}

#[tokio::test]
#[ignore = "live: runs the real codex CLI and costs tokens"]
async fn real_engine_tool_grandchild_has_no_visible_console_codex() {
    probe_console(
        EngineKind::Codex,
        CliRegistry::builtin(),
        Some("gpt-5.6-luna"),
    )
    .await;
}

#[tokio::test]
#[ignore = "live: runs the real opencode CLI and costs tokens"]
async fn real_engine_tool_grandchild_has_no_visible_console_opencode() {
    probe_console(
        EngineKind::Opencode,
        CliRegistry::builtin(),
        Some("opencode/nemotron-3.5-lightning-free"),
    )
    .await;
}
