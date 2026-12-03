//! Detection tests with fake CLIs in a temp PATH. Windows fakes are `.cmd` batch files
//! (exercising the hidden cmd fallback); Unix fakes are executable shell scripts.
#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use forge_core::engine::EngineKind;
use forge_engines::backend::Capabilities;
use forge_engines::detect::CliDetector;
use forge_engines::registry::{
    CliRegistry, CliSpec, ModeArgs, NonInteractiveMode, PlanUsageMode, PromptMode, ResumeMode,
    StreamFormat,
};
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-detect-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn fence_in(dir: &Path) -> ProcessFence {
    let project = ProjectDirs::open(dir).expect("open project");
    ProcessFence::for_project_with(&project, &|_| None).expect("fence")
}

fn fake_spec(command: &'static str) -> CliSpec {
    CliSpec {
        kind: EngineKind::Claude,
        command,
        capabilities: Capabilities {
            streaming_text: true,
            thinking: false,
            tool_calls: true,
            usage: true,
            exact_cost: false,
            resume: true,
            plan_usage: false,
            effort: false,
        },
        version_args: &["--version"],
        noninteractive: NonInteractiveMode::EngineArgs(&["-p"]),
        prompt: PromptMode::Argv { flag: None },
        resume: ResumeMode::Unsupported,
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
    }
}

fn detector(dir: &Path, bin: &Path) -> CliDetector {
    let pathext = if cfg!(windows) {
        ".COM;.EXE;.BAT;.CMD"
    } else {
        ""
    };
    CliDetector::new(fence_in(dir)).with_lookup(OsString::from(bin), OsString::from(pathext))
}

#[cfg(windows)]
fn write_fake_cli(bin: &Path, name: &str, body: &str) -> PathBuf {
    let shim = bin.join(format!("{name}.cmd"));
    std::fs::write(&shim, body).expect("write fake cli");
    shim
}

#[cfg(unix)]
fn write_fake_cli(bin: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = bin.join(name);
    std::fs::write(&script, body).expect("write fake cli");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[cfg(windows)]
fn cli_echoing(version: &str, count_file: Option<&Path>) -> String {
    let mut text = "@echo off\r\n".to_string();
    if let Some(count) = count_file {
        text.push_str(&format!("echo probe>>\"{}\"\r\n", count.display()));
    }
    text.push_str(&format!("echo {version}\r\n"));
    text
}

#[cfg(unix)]
fn cli_echoing(version: &str, count_file: Option<&Path>) -> String {
    let mut text = "#!/bin/sh\n".to_string();
    if let Some(count) = count_file {
        text.push_str(&format!("echo probe >> \"{}\"\n", count.display()));
    }
    text.push_str(&format!("echo {version}\n"));
    text
}

#[cfg(windows)]
fn cli_sleeping() -> String {
    // A pure-batch busy loop: the hang lives inside cmd.exe itself, so killing the
    // probed child leaves no orphaned grandchild behind.
    "@echo off\r\n:loop\r\ngoto loop\r\n".to_string()
}

#[cfg(unix)]
fn cli_sleeping() -> String {
    // Busy loop inside the script's own shell, for the same no-orphan reason.
    "#!/bin/sh\nwhile :; do :; done\n".to_string()
}

#[tokio::test]
async fn detects_fake_cli_and_caches_version() {
    let dir = scratch("cache");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let count = dir.join("count.txt");
    write_fake_cli(&bin, "fakecli", &cli_echoing("1.2.3", Some(&count)));

    let mut detector = detector(&dir, &bin);
    let spec = fake_spec("fakecli");

    let first = detector.detect_one(&spec).await.expect("first detection");
    assert_eq!(first.version, "1.2.3");
    let second = detector.detect_one(&spec).await.expect("second detection");
    assert_eq!(second.version, "1.2.3");

    // The second probe hit the cache: exactly one probe line in the count file.
    let probes = std::fs::read_to_string(&count).expect("count file");
    assert_eq!(
        probes.lines().count(),
        1,
        "cached detection must not probe again: {probes:?}"
    );
}

#[tokio::test]
async fn version_cache_invalidates_when_target_changes() {
    let dir = scratch("invalidate");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    write_fake_cli(&bin, "fakecli", &cli_echoing("1.2.3", None));

    let mut detector = detector(&dir, &bin);
    let spec = fake_spec("fakecli");
    let first = detector.detect_one(&spec).await.expect("first detection");
    assert_eq!(first.version, "1.2.3");

    // Rewrite the fake with a different size and version; the cache must notice.
    write_fake_cli(&bin, "fakecli", &cli_echoing("2.0.0-beta", None));
    let second = detector.detect_one(&spec).await.expect("second detection");
    assert_eq!(second.version, "2.0.0-beta");
}

#[tokio::test]
async fn version_command_timeout_is_a_detection_failure() {
    let dir = scratch("timeout");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    write_fake_cli(&bin, "slowcli", &cli_sleeping());

    let mut detector = detector(&dir, &bin).with_version_timeout(Duration::from_millis(400));
    let spec = fake_spec("slowcli");
    assert!(
        detector.detect_one(&spec).await.is_none(),
        "a version probe that never ends is a detection failure"
    );
}

#[tokio::test]
async fn missing_command_is_a_detection_failure() {
    let dir = scratch("missing");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");

    let mut detector = detector(&dir, &bin);
    let spec = fake_spec("definitely-missing-cli");
    assert!(detector.detect_one(&spec).await.is_none());
}

#[tokio::test]
async fn detect_all_reports_found_and_failures() {
    let dir = scratch("report");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    write_fake_cli(&bin, "fakecli", &cli_echoing("9.9.9", None));

    let mut detector = detector(&dir, &bin);
    let registry = CliRegistry::builtin();
    // None of the builtin commands exist in the fake PATH, so the report is all failures.
    let report = detector.detect_all(&registry).await;
    assert!(report.found.is_empty());
    assert_eq!(report.failures.len(), registry.kinds().count());
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.command == "claude" && f.reason.contains("PATH"))
    );
}
