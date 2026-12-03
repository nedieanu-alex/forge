//! Registry tests: launch construction without a shell, stdin preference, argv cap,
//! resume round trip and environment additions.

#![allow(clippy::expect_used)]

use std::ffi::OsString;
use std::path::PathBuf;

use forge_core::browser::BrowserAccess;
use forge_core::engine::EngineKind;
use forge_core::hydra::{McpCap, McpScope};
use forge_engines::backend::{Effort, McpAttach, TimeoutPolicy, TurnMode, TurnRequest};
use forge_engines::detect::DetectedCli;
use forge_engines::registry::{CliRegistry, MAX_ARGV_PROMPT_UTF16, StdinPlan};
use forge_engines::resolve::ResolvedProgram;

fn request(prompt: &str) -> TurnRequest {
    TurnRequest {
        prompt: prompt.to_string(),
        model: None,
        resume: None,
        mode: TurnMode::ReadOnly,
        effort: None,
        timeouts: TimeoutPolicy::default(),
        mcp: None,
    }
}

fn detected(kind: EngineKind, program: ResolvedProgram) -> DetectedCli {
    DetectedCli {
        kind,
        command: "fake",
        program,
        version: "1.0.0".to_string(),
        detected_at_ms: 0,
    }
}

fn native() -> ResolvedProgram {
    ResolvedProgram::Native {
        executable: PathBuf::from(if cfg!(windows) {
            r"C:\bin\engine.exe"
        } else {
            "/usr/bin/engine"
        }),
    }
}

fn mcp_attach() -> McpAttach {
    mcp_attach_with_scope(McpScope::heads_and_index())
}

fn mcp_attach_with_scope(scope: McpScope) -> McpAttach {
    McpAttach {
        exe: PathBuf::from("C:/Forge/forge.exe"),
        data_dir: PathBuf::from("G:/Forge/data"),
        cap: McpCap::try_from("0123456789abcdef0123456789abcdef").expect("cap"),
        scope,
        max_wait_s: 55,
    }
}

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn registry_builds_launch_without_a_shell() {
    let registry = CliRegistry::builtin();
    for kind in [
        EngineKind::Claude,
        EngineKind::Codex,
        EngineKind::CursorAgent,
        EngineKind::Opencode,
    ] {
        let det = detected(kind, native());
        let spec = registry
            .build_launch(kind, &det, &request("say pong"))
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert!(
            !spec.program.to_string_lossy().contains("cmd.exe"),
            "{kind:?} program must not be a shell"
        );
        let lower: Vec<String> = strings(&spec.args)
            .iter()
            .map(|a| a.to_ascii_lowercase())
            .collect();
        for shell in ["cmd", "cmd.exe", "sh", "bash", "powershell", "pwsh"] {
            assert!(
                !lower.iter().any(|a| a == shell),
                "{kind:?} argv contains shell {shell}: {lower:?}"
            );
        }
    }
}

#[test]
fn registry_prefers_stdin_prompt() {
    // Codex is the stdin-prompt engine in the builtin table.
    let registry = CliRegistry::builtin();
    let det = detected(EngineKind::Codex, native());
    let spec = registry
        .build_launch(EngineKind::Codex, &det, &request("say pong"))
        .unwrap_or_else(|e| panic!("{e}"));
    match spec.stdin {
        StdinPlan::WriteThenClose(bytes) => {
            assert_eq!(String::from_utf8_lossy(&bytes), "say pong")
        }
        _ => panic!("codex prompt must be WriteThenClose stdin"),
    }
    let argv = strings(&spec.args);
    assert!(
        !argv.iter().any(|a| a == "say pong"),
        "stdin prompt must not appear in argv: {argv:?}"
    );
    assert_eq!(argv.first().map(String::as_str), Some("exec"));
    assert!(argv.contains(&"--json".to_string()));
}

#[test]
fn registry_rejects_argv_prompt_over_30000_utf16_units() {
    let registry = CliRegistry::builtin();
    let det = detected(EngineKind::Claude, native());

    let over = "a".repeat(MAX_ARGV_PROMPT_UTF16 + 1);
    let err = registry
        .build_launch(EngineKind::Claude, &det, &request(&over))
        .err();
    assert!(err.is_some(), "oversized argv prompt must be rejected");

    let at = "a".repeat(MAX_ARGV_PROMPT_UTF16);
    assert!(
        registry
            .build_launch(EngineKind::Claude, &det, &request(&at))
            .is_ok(),
        "a prompt exactly at the cap is accepted"
    );

    // UTF-16 units, not bytes: a 4-byte emoji counts as two units.
    let mut units = String::new();
    for _ in 0..MAX_ARGV_PROMPT_UTF16 / 2 {
        units.push('\u{1F600}');
    }
    assert!(
        registry
            .build_launch(EngineKind::Claude, &det, &request(&units))
            .is_ok(),
        "surrogate pairs count as two UTF-16 units, exactly at the cap"
    );
}

#[test]
fn resume_token_round_trips_into_launch_spec() {
    let registry = CliRegistry::builtin();
    for kind in [
        EngineKind::Claude,
        EngineKind::Codex,
        EngineKind::CursorAgent,
        EngineKind::Opencode,
    ] {
        let det = detected(kind, native());
        let mut req = request("say pong again");
        req.resume = Some(forge_core::engine::ResumeToken::new("session-42"));
        let spec = registry
            .build_launch(kind, &det, &req)
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let argv = strings(&spec.args);
        assert!(
            argv.iter().any(|a| a == "session-42"),
            "{kind:?} resume token missing from argv: {argv:?}"
        );
        match kind {
            EngineKind::Claude => assert!(argv.contains(&"--resume".to_string())),
            EngineKind::Codex => assert!(argv.contains(&"resume".to_string())),
            EngineKind::CursorAgent => assert!(argv.contains(&"--resume".to_string())),
            EngineKind::Opencode => assert!(argv.contains(&"--session".to_string())),
            _ => {}
        }
    }
}

#[test]
fn engine_env_additions_do_not_replace_fenced_temp_vars() {
    let registry = CliRegistry::builtin();
    for kind in registry.kinds() {
        let det = detected(kind, native());
        let spec = registry
            .build_launch(kind, &det, &request("hi"))
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        for (key, _) in &spec.env {
            let key = key.to_string_lossy();
            for fenced in ["TEMP", "TMP", "TMPDIR", "CARGO_HOME", "RUSTUP_HOME"] {
                assert_ne!(
                    key, fenced,
                    "{kind:?} env addition {key} replaces a fenced variable"
                );
            }
        }
    }
}

#[test]
fn argv_prompt_through_cmd_fallback_is_rejected() {
    // Claude uses an argv prompt; a cmd-shim resolution must refuse the combination.
    let registry = CliRegistry::builtin();
    let det = detected(
        EngineKind::Claude,
        ResolvedProgram::CmdShim {
            shim: PathBuf::from(r"C:\bin\claude.cmd"),
        },
    );
    assert!(
        registry
            .build_launch(EngineKind::Claude, &det, &request("hi"))
            .is_err(),
        "cmd fallback plus argv prompt is unsafe and must be rejected"
    );
}

#[test]
fn argv_prompt_starting_with_dash_is_never_an_option() {
    // A positional prompt like `--dangerously-skip-permissions` must stay a prompt.
    let registry = CliRegistry::builtin();
    for kind in [
        EngineKind::Claude,
        EngineKind::CursorAgent,
        EngineKind::Opencode,
    ] {
        let launch = registry
            .build_launch(
                kind,
                &detected(kind, native()),
                &request("--dangerously-skip-permissions"),
            )
            .expect("launch");
        let args = strings(&launch.args);
        assert!(
            !args.iter().any(|a| a == "--dangerously-skip-permissions"),
            "{kind:?}: prompt became an option: {args:?}"
        );
        assert_eq!(
            args.last().map(String::as_str),
            Some(" --dangerously-skip-permissions"),
            "{kind:?}: prompt is the last positional"
        );
    }
}

#[test]
fn node_script_resolution_prepends_script_arg() {
    let registry = CliRegistry::builtin();
    let det = detected(
        EngineKind::Claude,
        ResolvedProgram::NodeScript {
            node: PathBuf::from(r"C:\bin\node.exe"),
            script: PathBuf::from(r"C:\bin\node_modules\cli\bin.js"),
            shim: PathBuf::from(r"C:\bin\claude.cmd"),
        },
    );
    let spec = registry
        .build_launch(EngineKind::Claude, &det, &request("hi"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(spec.program, PathBuf::from(r"C:\bin\node.exe"));
    assert_eq!(
        spec.args.first().map(|a| a.to_string_lossy().into_owned()),
        Some(r"C:\bin\node_modules\cli\bin.js".to_string())
    );
    // The prompt is the final positional argument.
    assert_eq!(
        spec.args.last().map(|a| a.to_string_lossy().into_owned()),
        Some("hi".to_string())
    );
}

fn argv_for(kind: EngineKind, mode: TurnMode, resume: bool, effort: Option<Effort>) -> Vec<String> {
    let registry = CliRegistry::builtin();
    let det = detected(kind, native());
    let mut req = request("say pong");
    req.mode = mode;
    req.effort = effort;
    if resume {
        req.resume = Some(forge_core::engine::ResumeToken::new("session-42"));
    }
    let spec = registry
        .build_launch(kind, &det, &req)
        .unwrap_or_else(|e| panic!("{kind:?} {mode:?} resume={resume}: {e}"));
    strings(&spec.args)
}

const ALL_KINDS: [EngineKind; 4] = [
    EngineKind::Claude,
    EngineKind::Codex,
    EngineKind::CursorAgent,
    EngineKind::Opencode,
];

#[test]
fn read_only_mode_args_per_engine() {
    for kind in ALL_KINDS {
        let argv = argv_for(kind, TurnMode::ReadOnly, false, None);
        match kind {
            EngineKind::Claude => {
                assert!(
                    argv.windows(2).any(|w| w == ["--permission-mode", "plan"]),
                    "{argv:?}"
                )
            }
            EngineKind::Codex => {
                assert!(
                    argv.iter().any(|a| a == "sandbox_mode=\"read-only\""),
                    "{argv:?}"
                )
            }
            EngineKind::CursorAgent => {
                assert!(argv.windows(2).any(|w| w == ["--mode", "plan"]), "{argv:?}")
            }
            EngineKind::Opencode => {
                assert!(
                    argv.windows(2).any(|w| w == ["--agent", "plan"]),
                    "{argv:?}"
                )
            }
            _ => {}
        }
    }
}

#[test]
fn build_mode_args_per_engine() {
    for kind in ALL_KINDS {
        let argv = argv_for(kind, TurnMode::Build, false, None);
        match kind {
            EngineKind::Claude => assert!(
                argv.windows(2)
                    .any(|w| w == ["--permission-mode", "acceptEdits"]),
                "{argv:?}"
            ),
            EngineKind::Codex => assert!(
                argv.iter().any(|a| a == "sandbox_mode=\"workspace-write\""),
                "{argv:?}"
            ),
            EngineKind::CursorAgent => {
                assert!(!argv.iter().any(|a| a == "--force"), "{argv:?}");
                assert!(!argv.iter().any(|a| a == "--mode"), "{argv:?}");
            }
            EngineKind::Opencode => {
                assert!(
                    argv.windows(2).any(|w| w == ["--agent", "build"]),
                    "{argv:?}"
                )
            }
            _ => {}
        }
    }
}

#[test]
fn cursor_build_launch_has_no_force_flag() {
    let argv = argv_for(EngineKind::CursorAgent, TurnMode::Build, false, None);
    assert!(!argv.iter().any(|a| a == "--force"), "{argv:?}");
    assert!(!argv.iter().any(|a| a == "--mode"), "{argv:?}");
    insta::assert_json_snapshot!(argv);
}

#[test]
fn no_engine_launch_uses_bypass_flags() {
    const BANNED: &[&str] = &[
        "--dangerously-skip-permissions",
        "bypassPermissions",
        "--dangerously-bypass-approvals-and-sandbox",
        "--approve-for-me",
        "approval_policy",
        "--yolo",
        "--auto",
        "--force",
    ];
    for kind in ALL_KINDS {
        for mode in [TurnMode::ReadOnly, TurnMode::Build] {
            for resume in [false, true] {
                let argv = argv_for(kind, mode, resume, Some(Effort::High));
                for banned in BANNED {
                    assert!(
                        !argv.iter().any(|a| a.contains(banned)),
                        "{kind:?} {mode:?} resume={resume} contains banned {banned}: {argv:?}"
                    );
                }
            }
        }
    }

    // MCP attachment must never need a bypass flag either.
    let registry = CliRegistry::builtin();
    for kind in [EngineKind::Claude, EngineKind::Codex, EngineKind::Opencode] {
        let mut req = request("say pong");
        req.mode = TurnMode::Build;
        req.mcp = Some(mcp_attach());
        let launch = registry
            .build_launch(kind, &detected(kind, native()), &req)
            .expect("mcp launch");
        let argv = strings(&launch.args);
        let env: Vec<String> = launch
            .env
            .iter()
            .map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.to_string_lossy()))
            .collect();
        for banned in BANNED {
            assert!(
                !argv.iter().any(|a| a.contains(banned)) && !env.iter().any(|a| a.contains(banned)),
                "{kind:?} MCP launch contains banned {banned}: {argv:?} {env:?}"
            );
        }
    }
}

#[test]
fn effort_args_per_engine() {
    let argv = argv_for(
        EngineKind::Claude,
        TurnMode::ReadOnly,
        false,
        Some(Effort::XHigh),
    );
    assert!(
        argv.windows(2).any(|w| w == ["--effort", "xhigh"]),
        "{argv:?}"
    );

    let argv = argv_for(
        EngineKind::Codex,
        TurnMode::ReadOnly,
        false,
        Some(Effort::Low),
    );
    assert!(
        argv.iter().any(|a| a == "model_reasoning_effort=\"low\""),
        "codex effort must use the measured TOML quoting: {argv:?}"
    );

    // Engines without a documented effort flag ignore effort entirely.
    for kind in [EngineKind::CursorAgent, EngineKind::Opencode] {
        let argv = argv_for(kind, TurnMode::ReadOnly, false, Some(Effort::High));
        assert!(
            !argv
                .iter()
                .any(|a| a.contains("effort") || a.contains("high")),
            "{kind:?} must ignore effort: {argv:?}"
        );
    }

    // Capabilities agree with the table.
    let registry = CliRegistry::builtin();
    assert!(
        registry
            .spec(EngineKind::Claude)
            .map(|s| s.capabilities.effort)
            == Some(true)
    );
    assert!(
        registry
            .spec(EngineKind::Codex)
            .map(|s| s.capabilities.effort)
            == Some(true)
    );
    assert!(
        registry
            .spec(EngineKind::CursorAgent)
            .map(|s| s.capabilities.effort)
            == Some(false)
    );
    assert!(
        registry
            .spec(EngineKind::Opencode)
            .map(|s| s.capabilities.effort)
            == Some(false)
    );
}

#[test]
fn resume_keeps_mode_and_effort() {
    for kind in ALL_KINDS {
        let argv = argv_for(kind, TurnMode::Build, true, Some(Effort::Low));
        assert!(
            argv.iter().any(|a| a == "session-42"),
            "{kind:?} resume token missing: {argv:?}"
        );
        match kind {
            EngineKind::Claude => {
                assert!(
                    argv.windows(2)
                        .any(|w| w == ["--permission-mode", "acceptEdits"]),
                    "{argv:?}"
                );
                assert!(
                    argv.windows(2).any(|w| w == ["--effort", "low"]),
                    "{argv:?}"
                );
            }
            EngineKind::Codex => {
                assert!(
                    argv.iter().any(|a| a == "sandbox_mode=\"workspace-write\""),
                    "{argv:?}"
                );
                assert!(
                    argv.iter().any(|a| a == "model_reasoning_effort=\"low\""),
                    "{argv:?}"
                );
            }
            EngineKind::CursorAgent => {
                assert!(!argv.iter().any(|a| a == "--force"), "{argv:?}");
            }
            EngineKind::Opencode => {
                assert!(
                    argv.windows(2).any(|w| w == ["--agent", "build"]),
                    "{argv:?}"
                );
            }
            _ => {}
        }
    }
}

#[test]
fn launch_modes_match_d61_per_engine() {
    for kind in ALL_KINDS {
        for mode in [TurnMode::ReadOnly, TurnMode::Build] {
            let argv = argv_for(kind, mode, false, None);
            match (kind, mode) {
                (EngineKind::Claude, TurnMode::ReadOnly) => assert!(
                    argv.windows(2).any(|w| w == ["--permission-mode", "plan"]),
                    "{argv:?}"
                ),
                (EngineKind::Claude, TurnMode::Build) => assert!(
                    argv.windows(2)
                        .any(|w| w == ["--permission-mode", "acceptEdits"]),
                    "{argv:?}"
                ),
                (EngineKind::Codex, TurnMode::ReadOnly) => assert!(
                    argv.iter().any(|a| a == "sandbox_mode=\"read-only\""),
                    "{argv:?}"
                ),
                (EngineKind::Codex, TurnMode::Build) => assert!(
                    argv.iter().any(|a| a == "sandbox_mode=\"workspace-write\""),
                    "{argv:?}"
                ),
                (EngineKind::CursorAgent, TurnMode::ReadOnly) => {
                    assert!(argv.windows(2).any(|w| w == ["--mode", "plan"]), "{argv:?}")
                }
                (EngineKind::CursorAgent, TurnMode::Build) => {
                    assert!(!argv.iter().any(|a| a == "--force"), "{argv:?}");
                    assert!(!argv.iter().any(|a| a == "--mode"), "{argv:?}");
                }
                (EngineKind::Opencode, TurnMode::ReadOnly) => assert!(
                    argv.windows(2).any(|w| w == ["--agent", "plan"]),
                    "{argv:?}"
                ),
                (EngineKind::Opencode, TurnMode::Build) => assert!(
                    argv.windows(2).any(|w| w == ["--agent", "build"]),
                    "{argv:?}"
                ),
                _ => panic!("unexpected engine/mode pair"),
            }
        }
    }
}

#[test]
fn registry_rejects_bad_model_before_substitution() {
    let registry = CliRegistry::builtin();
    for bad in ["-opus", "bad\nmodel"] {
        let mut req = request("say pong");
        req.model = Some(bad.to_string());
        let err = registry
            .build_launch(
                EngineKind::Claude,
                &detected(EngineKind::Claude, native()),
                &req,
            )
            .err()
            .expect("bad model must be rejected");
        assert!(
            matches!(err, forge_engines::error::EngineError::Config(ref message)
                if message.contains("not start with '-'")),
            "{bad:?}: {err}"
        );
    }
}

fn launch_with_mcp_scope(kind: EngineKind, mode: TurnMode, scope: McpScope) -> Vec<String> {
    let registry = CliRegistry::builtin();
    let mut req = request("say pong");
    req.mode = mode;
    req.mcp = Some(mcp_attach_with_scope(scope));
    let launch = registry
        .build_launch(kind, &detected(kind, native()), &req)
        .expect("mcp launch");
    strings(&launch.args)
}

const HEAD_TOOLS: [&str; 7] = [
    "subagent_create",
    "subagent_wait",
    "subagent_send",
    "subagent_list",
    "subagent_interrupt",
    "subagent_close",
    "subagent_merge",
];

fn scoped_tools(scope: McpScope) -> Vec<&'static str> {
    let mut tools = Vec::new();
    if scope == McpScope::heads_and_index() {
        tools.extend(HEAD_TOOLS);
    }
    tools.push("codegraph_explore");
    tools
}

#[test]
fn claude_mcp_launch_allows_only_scoped_forge_tools() {
    for (mode, scope) in [
        (TurnMode::Build, McpScope::heads_and_index()),
        (TurnMode::Build, McpScope::index_only()),
        (TurnMode::ReadOnly, McpScope::index_only()),
    ] {
        let argv = launch_with_mcp_scope(EngineKind::Claude, mode, scope);
        let allowed = argv
            .iter()
            .filter_map(|arg| arg.strip_prefix("--allowedTools="))
            .collect::<Vec<_>>();
        assert_eq!(allowed.len(), 1, "{mode:?} {scope:?}: {argv:?}");
        let expected = scoped_tools(scope)
            .into_iter()
            .map(|tool| format!("mcp__forge__{tool}"))
            .collect::<Vec<_>>();
        assert_eq!(
            allowed[0].split(',').collect::<Vec<_>>(),
            expected.iter().map(String::as_str).collect::<Vec<_>>(),
            "{mode:?} {scope:?}: {argv:?}"
        );
        assert!(
            !argv.iter().any(|arg| arg == "--strict-mcp-config"),
            "the additive Forge server must not hide the user's own MCP servers: {argv:?}"
        );
        assert!(
            !argv.iter().any(|arg| arg.contains("mcp__forge__*")),
            "Forge tools are named exactly, never server-wide globs: {argv:?}"
        );
    }
}

#[test]
fn codex_mcp_launch_approves_only_scoped_forge_tools() {
    for scope in [McpScope::heads_and_index(), McpScope::index_only()] {
        let argv = launch_with_mcp_scope(EngineKind::Codex, TurnMode::Build, scope);
        let tools = scoped_tools(scope);
        let enabled = format!(
            "mcp_servers.forge.enabled_tools=[{}]",
            tools
                .iter()
                .map(|tool| format!("\"{tool}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(
            argv.iter().any(|arg| arg == &enabled),
            "{scope:?}: {argv:?}"
        );
        for tool in &tools {
            let key = format!("mcp_servers.forge.tools.{tool}.approval_mode=\"approve\"");
            assert!(
                argv.iter().any(|arg| arg == &key),
                "{scope:?} {tool}: {argv:?}"
            );
        }
        for absent in HEAD_TOOLS
            .into_iter()
            .filter(|tool| !tools.contains(tool))
            .map(|tool| format!("mcp_servers.forge.tools.{tool}.approval_mode=\"approve\""))
        {
            assert!(
                !argv.iter().any(|arg| arg == &absent),
                "index-only scope must not approve a head tool: {argv:?}"
            );
        }
        assert!(
            !argv
                .iter()
                .any(|arg| arg.contains("default_tools_approval_mode")),
            "approval stays per tool, not per server default: {argv:?}"
        );
    }
}

#[test]
fn opencode_mcp_config_allows_only_scoped_forge_tools() {
    for scope in [McpScope::heads_and_index(), McpScope::index_only()] {
        let registry = CliRegistry::builtin();
        let mut req = request("say pong");
        req.mode = TurnMode::Build;
        req.mcp = Some(mcp_attach_with_scope(scope));
        let launch = registry
            .build_launch(
                EngineKind::Opencode,
                &detected(EngineKind::Opencode, native()),
                &req,
            )
            .expect("mcp launch");
        let inline = launch
            .env
            .iter()
            .find(|(key, _)| key.to_string_lossy() == "OPENCODE_CONFIG_CONTENT")
            .map(|(_, value)| value.to_string_lossy().into_owned())
            .expect("opencode inline config");
        let parsed: serde_json::Value = serde_json::from_str(&inline).expect("env json");
        let expected = scoped_tools(scope)
            .into_iter()
            .map(|tool| {
                serde_json::json!({
                    "action": format!("forge_{tool}"),
                    "resource": "*",
                    "effect": "allow",
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(parsed["permissions"], serde_json::json!(expected));
    }
}

#[test]
fn launch_attaches_mcp_per_engine() {
    let registry = CliRegistry::builtin();
    let mut out = serde_json::Map::new();
    for kind in [EngineKind::Claude, EngineKind::Codex, EngineKind::Opencode] {
        let mut req = request("say pong");
        req.mode = TurnMode::Build;
        req.mcp = Some(mcp_attach());
        let launch = registry
            .build_launch(kind, &detected(kind, native()), &req)
            .expect("mcp launch");
        let env: Vec<String> = launch
            .env
            .iter()
            .map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.to_string_lossy()))
            .collect();
        out.insert(
            format!("{kind:?}"),
            serde_json::json!({
                "argv": strings(&launch.args),
                "env": env,
            }),
        );
    }
    insta::assert_json_snapshot!(serde_json::Value::Object(out.clone()));

    let claude_argv = out["Claude"]["argv"].as_array().expect("claude argv");
    assert!(
        claude_argv
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.starts_with("--mcp-config="))),
        "claude MCP argv missing"
    );
    let codex_argv = out["Codex"]["argv"].as_array().expect("codex argv");
    assert!(
        codex_argv.iter().any(|v| {
            v.as_str()
                .is_some_and(|s| s.starts_with("mcp_servers.forge.command="))
        }),
        "codex MCP argv missing"
    );
    let opencode_env = out["Opencode"]["env"].as_array().expect("opencode env");
    let inline = opencode_env
        .iter()
        .find_map(|v| v.as_str())
        .expect("opencode inline env");
    assert!(inline.starts_with("OPENCODE_CONFIG_CONTENT="));
    let parsed: serde_json::Value =
        serde_json::from_str(&inline["OPENCODE_CONFIG_CONTENT=".len()..]).expect("env json");
    assert_eq!(parsed["mcp"]["servers"]["forge"]["type"], "local");
}

#[test]
fn launch_argv_allowed_tools_built_from_scope() {
    let registry = CliRegistry::builtin();
    let scope = McpScope::heads_and_index().with_browser(BrowserAccess::Full);
    let mut out = serde_json::Map::new();
    for kind in [EngineKind::Claude, EngineKind::Codex, EngineKind::Opencode] {
        let mut req = request("say pong");
        req.mode = TurnMode::Build;
        req.mcp = Some(mcp_attach_with_scope(scope));
        let launch = registry
            .build_launch(kind, &detected(kind, native()), &req)
            .expect("browser scoped mcp launch");
        out.insert(
            format!("{kind:?}"),
            serde_json::json!({
                "argv": strings(&launch.args),
                "env": launch.env.iter().map(|(k, v)| {
                    format!("{}={}", k.to_string_lossy(), v.to_string_lossy())
                }).collect::<Vec<_>>(),
            }),
        );
    }
    insta::assert_json_snapshot!(serde_json::Value::Object(out.clone()));
    let claude = out["Claude"]["argv"]
        .as_array()
        .expect("claude argv")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    for tool in [
        "browser_navigate",
        "browser_click",
        "browser_type",
        "browser_press_key",
        "browser_screenshot",
    ] {
        assert!(
            claude.contains(&format!("mcp__forge__{tool}")),
            "Claude argv lacks {tool}: {claude}"
        );
    }
    assert!(
        !claude.contains("browser_sign_in"),
        "NoSignIns means the sign-in tool is absent: {claude}"
    );
}

#[test]
fn launch_without_mcp_unchanged() {
    let registry = CliRegistry::builtin();
    for kind in [EngineKind::Claude, EngineKind::Codex, EngineKind::Opencode] {
        let launch = registry
            .build_launch(kind, &detected(kind, native()), &request("say pong"))
            .expect("launch");
        let argv = strings(&launch.args);
        assert!(!argv.iter().any(|a| a == "--mcp-config"), "{argv:?}");
        assert!(
            !argv.iter().any(|a| a.contains("mcp_servers.forge")),
            "{argv:?}"
        );
        assert!(
            !launch
                .env
                .iter()
                .any(|(k, _)| k.to_string_lossy() == "OPENCODE_CONFIG_CONTENT"),
            "env contains MCP config without an MCP attachment"
        );
    }
}

#[test]
fn cursor_cannot_lead_a_pair() {
    let registry = CliRegistry::builtin();
    let mut req = request("say pong");
    req.mcp = Some(mcp_attach());
    let err = match registry.build_launch(
        EngineKind::CursorAgent,
        &detected(EngineKind::CursorAgent, native()),
        &req,
    ) {
        Err(err) => err,
        Ok(_) => panic!("cursor has no supported per-turn MCP mechanism"),
    };
    assert!(err.to_string().contains("cannot lead a pair"), "{err}");
}
