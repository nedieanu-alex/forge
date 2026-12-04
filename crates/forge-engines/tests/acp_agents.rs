#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use forge_core::acp::{AgentOrigin, UserAgent};
use forge_engines::acp::agents::{
    FoundAgent, PINNED_REGISTRY, cmd_file_stem, find_agents, parse_registry, platform_key,
};
use forge_engines::detect::CliDetector;
use forge_engines::resolve::ResolvedProgram;
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-acp-agents-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin")).expect("create scratch");
    dir
}

fn detector(dir: &Path) -> CliDetector {
    let project = ProjectDirs::open(dir).expect("open project");
    let fence = ProcessFence::for_project_with(&project, &|_| None).expect("fence");
    let pathext = if cfg!(windows) {
        ".COM;.EXE;.BAT;.CMD"
    } else {
        ""
    };
    CliDetector::new(fence).with_lookup(OsString::from(dir.join("bin")), OsString::from(pathext))
}

#[cfg(windows)]
fn fake_binary(dir: &Path, name: &str) -> PathBuf {
    let file = dir.join("bin").join(format!("{name}.exe"));
    std::fs::write(&file, b"").expect("write fake binary");
    file
}

#[cfg(unix)]
fn fake_binary(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = dir.join("bin").join(name);
    std::fs::write(&file, b"#!/bin/sh\n").expect("write fake binary");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake binary");
    file
}

fn row<'a>(found: &'a [FoundAgent], id: &str) -> Option<&'a FoundAgent> {
    found.iter().find(|row| row.agent.as_str() == id)
}

fn native(path: PathBuf) -> ResolvedProgram {
    ResolvedProgram::Native { executable: path }
}

#[test]
fn registry_agents_match_path_by_cmd_file_name() {
    let dir = scratch("match");
    let devin = fake_binary(&dir, "devin");
    let opencode = fake_binary(&dir, "opencode");
    let catalogue = parse_registry(PINNED_REGISTRY).expect("pinned registry parses");
    let users = vec![
        UserAgent {
            name: "My Devin!".into(),
            command: "devin".into(),
            args: vec!["acp".into()],
        },
        UserAgent {
            name: "Pinned".into(),
            command: devin.to_string_lossy().into_owned(),
            args: vec![],
        },
        UserAgent {
            name: "Ghost".into(),
            command: "ghost-agent".into(),
            args: vec![],
        },
    ];
    let found = find_agents(&catalogue, &users, &detector(&dir));

    let devin_row = row(&found, "devin").expect("devin listed");
    assert_eq!(devin_row.origin, AgentOrigin::Registry);
    let launch = devin_row.launch.as_ref().expect("devin found on PATH");
    assert_eq!(launch.program, native(devin.clone()));
    assert_eq!(launch.args, vec!["acp".to_owned()]);
    assert_eq!(devin_row.not_installed_runner, None);

    let gemini = row(&found, "gemini").expect("gemini listed");
    assert!(gemini.launch.is_none());
    assert_eq!(gemini.not_installed_runner.as_deref(), Some("npx"));

    assert!(row(&found, "claude-acp").is_none());
    assert!(row(&found, "codex-acp").is_none());

    let opencodes: Vec<&FoundAgent> = found
        .iter()
        .filter(|row| row.name.contains("OpenCode"))
        .collect();
    assert_eq!(opencodes.len(), 1, "{opencodes:?}");
    assert_eq!(opencodes[0].agent.as_str(), "opencode");
    let launch = opencodes[0]
        .launch
        .as_ref()
        .expect("opencode found on PATH");
    assert_eq!(launch.program, native(opencode));

    let mine = row(&found, "user-my-devin").expect("user agent listed");
    assert_eq!(mine.origin, AgentOrigin::User);
    assert_eq!(
        mine.launch.as_ref().map(|launch| &launch.program),
        Some(&native(devin.clone()))
    );
    let pinned = row(&found, "user-pinned").expect("absolute user agent listed");
    assert_eq!(
        pinned.launch.as_ref().map(|launch| &launch.program),
        Some(&native(devin))
    );
    let ghost = row(&found, "user-ghost").expect("unresolved user agent listed");
    assert!(ghost.launch.is_none());
}

#[test]
fn pinned_registry_parses() {
    let catalogue = parse_registry(PINNED_REGISTRY).expect("pinned registry parses");
    assert!(catalogue.len() >= 40, "{}", catalogue.len());
    let devin = catalogue
        .iter()
        .find(|agent| agent.id.as_str() == "devin")
        .expect("devin in the registry");
    assert_eq!(devin.name, "Devin");
    if platform_key().is_some() {
        let binary = devin.binary.as_ref().expect("devin has a binary entry");
        assert_eq!(cmd_file_stem(&binary.cmd), Some("devin"));
    }
    let gemini = catalogue
        .iter()
        .find(|agent| agent.id.as_str() == "gemini")
        .expect("gemini in the registry");
    assert_eq!(gemini.runner.as_deref(), Some("npx"));
    assert_eq!(
        cmd_file_stem("./dist-package\\cursor-agent.cmd"),
        Some("cursor-agent")
    );
    assert_eq!(cmd_file_stem("./bin/kimchi"), Some("kimchi"));
    assert_eq!(cmd_file_stem("C:evil.exe"), None);
}

#[test]
fn registry_args_with_bypass_flags_are_refused() {
    let platform = platform_key().expect("supported platform");
    let entry = |id: &str, args: Vec<String>| {
        serde_json::json!({
            "id": id,
            "name": id,
            "future_field": {"x": 1},
            "distribution": {"binary": {platform: {"cmd": format!("./{id}.exe"), "args": args}}}
        })
    };
    let many: Vec<String> = (0..17).map(|n| n.to_string()).collect();
    let registry = serde_json::json!({
        "version": "1.0.0",
        "agents": [
            entry("safe", vec!["acp".into()]),
            entry("skipper", vec!["acp".into(), "--dangerously-skip-permissions".into()]),
            entry("yolo", vec!["--YOLO".into()]),
            entry("bypasser", vec!["--permission-mode=bypassPermissions".into()]),
            entry("forcer", vec!["--force".into()]),
            entry("bell", vec!["a\u{7}b".into()]),
            entry("many", many),
            entry("Bad Id", vec![]),
        ],
    });
    let catalogue = parse_registry(registry.to_string().as_bytes()).expect("registry parses");
    assert_eq!(catalogue.len(), 7);

    let dir = scratch("bypass");
    for agent in &catalogue {
        fake_binary(&dir, agent.id.as_str());
    }
    let found = find_agents(&catalogue, &[], &detector(&dir));
    let ids: Vec<&str> = found.iter().map(|row| row.agent.as_str()).collect();
    assert_eq!(ids, vec!["safe"]);
    assert!(found[0].launch.is_some());
}
