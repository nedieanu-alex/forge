//! The CLI registry: a data table keyed by `EngineKind` describing how each engine CLI
//! is launched, plus construction of a [`LaunchSpec`] from a detection and a request.
//!
//! Research evidence lives in `docs/plans/M2-engine-cli-notes.md`. The cursor-agent row
//! is unverified: the CLI is not installed on the dev PC, so its flags come from the
//! vendor docs (<https://cursor.com/docs/cli/reference/parameters>,
//! <https://cursor.com/docs/cli/headless>) and have never been probed.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use forge_core::engine::EngineKind;

use crate::backend::{Capabilities, McpAttach, McpMode, TurnRequest};
use crate::detect::DetectedCli;
use crate::error::EngineError;
use crate::resolve::ResolvedProgram;

/// Placeholder inside resume args where the resume token is substituted.
pub const RESUME_PLACEHOLDER: &str = "{resume}";
/// Placeholder inside model args where the model name is substituted.
pub const MODEL_PLACEHOLDER: &str = "{model}";
/// Placeholder inside effort args where the lowercase effort level is substituted.
pub const EFFORT_PLACEHOLDER: &str = "{effort}";
/// Maximum prompt length passed through argv, in UTF-16 code units. Windows command
/// lines cap near 32767; Forge rejects earlier rather than relying on the OS error.
pub const MAX_ARGV_PROMPT_UTF16: usize = 30000;

/// How a CLI is driven non-interactively.
pub enum NonInteractiveMode {
    /// Exact argument prefix for a headless streaming turn.
    EngineArgs(&'static [&'static str]),
}

/// How the prompt reaches the engine.
pub enum PromptMode {
    /// Written to the child's stdin.
    Stdin {
        /// Close stdin after writing (most CLIs read to EOF).
        close_after_write: bool,
    },
    /// Passed as an argument: positional when `flag` is `None`, or after a flag.
    Argv {
        /// The flag before the prompt, if the CLI uses one.
        flag: Option<&'static str>,
    },
}

/// How a session is resumed.
pub enum ResumeMode {
    /// The CLI cannot resume headlessly.
    Unsupported,
    /// Full replacement for the noninteractive args when resuming, with
    /// [`RESUME_PLACEHOLDER`] marking where the token goes.
    EngineArgs(&'static [&'static str]),
}

/// The stdout stream shape.
pub enum StreamFormat {
    /// Newline-delimited JSON.
    Ndjson,
}

/// How plan/quota usage is read outside a turn.
pub enum PlanUsageMode {
    /// No documented headless reader. Forge never scrapes account pages.
    Unsupported,
    /// A CLI command that prints usage, run through the same resolver, fence and timeout.
    EngineCommand(&'static [&'static str]),
}

/// Per-engine arguments selecting what a turn may do. Never a bypass flag:
/// `--dangerously-skip-permissions`, `bypassPermissions`,
/// `--dangerously-bypass-approvals-and-sandbox`, `--yolo` and `--auto` approvals are
/// banned in both modes.
pub struct ModeArgs {
    /// Arguments for [`crate::backend::TurnMode::ReadOnly`].
    pub read_only: &'static [&'static str],
    /// Arguments for [`crate::backend::TurnMode::Build`].
    pub build: &'static [&'static str],
}

/// One row of the registry data table.
pub struct CliSpec {
    /// Which engine.
    pub kind: EngineKind,
    /// The command name resolved on PATH.
    pub command: &'static str,
    /// What the engine can report or do.
    pub capabilities: Capabilities,
    /// Arguments that print the version.
    pub version_args: &'static [&'static str],
    /// Headless streaming invocation.
    pub noninteractive: NonInteractiveMode,
    /// Prompt transport.
    pub prompt: PromptMode,
    /// Resume invocation.
    pub resume: ResumeMode,
    /// Stdout stream shape.
    pub stream: StreamFormat,
    /// Mode selection arguments, appended to both fresh and resumed turns.
    pub mode_args: ModeArgs,
    /// Model override arguments, with [`MODEL_PLACEHOLDER`] for the value.
    pub model_args: &'static [&'static str],
    /// Effort arguments, with [`EFFORT_PLACEHOLDER`] for the lowercase level.
    /// Empty means the engine has no documented effort flag and effort is ignored.
    pub effort_args: &'static [&'static str],
    /// Engine-specific environment additions. Never fence variables: `ProcessFence`
    /// owns the baseline and these must not replace it.
    pub extra_env: &'static [(&'static str, &'static str)],
    /// How this CLI receives the per-turn Forge MCP server.
    pub mcp: McpMode,
    /// Plan/quota reader.
    pub plan_usage: PlanUsageMode,
}

// Evidence for each row, from `docs/plans/M2-engine-cli-notes.md` plus local `--help`
// probes run 2026-12-03 on the dev PC (claude 2.1.280, codex 0.165.0, opencode 2.2.5):
//
// claude: headless `claude -p --output-format stream-json --verbose` (notes "Invocation
//   shapes"); resume `--resume <id>` measured in `claude/resume.ndjson`. Prompt is
//   positional argv: raw stdin did not substitute for a positional prompt in the probe
//   (notes open question 2), so stdin is not proven for this CLI. Mode: `plan` and
//   `acceptEdits` are both measured choices of `--permission-mode` in the local
//   `claude --help`. Effort: `low medium high xhigh max` measured in the same help.
//
// codex: `codex exec --json` measured in `codex/ping.ndjson`; `--skip-git-repo-check`
//   was used in the probes so a turn does not depend on a git repo. Resume
//   `codex exec resume --json <id>` measured in `codex/resume.ndjson`. Prompt via stdin:
//   the vendor docs say stdin is the prompt when the positional argument is omitted, and
//   the measured fixtures prove the CLI consumes stdin in exec mode; a direct stdin-only
//   prompt probe has not been run. Mode: `--sandbox` exists on `exec` but NOT on
//   `exec resume` (measured local `--help` of both), so the mode is passed uniformly as
//   `-c sandbox_mode='"<mode>"'`; `sandbox_mode` is the documented config key
//   (learn.chatgpt.com config docs) and `-c` overrides have the highest precedence.
//   Effort `-c model_reasoning_effort='"<level>"'` is the measured quoting pattern from
//   the notes. The `windows.sandbox` elevated workaround is deliberately NOT baked in.
//
// opencode: `opencode run --format json` measured in `opencode/ping.ndjson`.
//   `--standalone` is included because the notes show it runs a private server child
//   instead of connecting to the user's background service; a turn owns its process
//   tree, so the private tree is the containable shape. Resume `--session <id>` measured
//   in `opencode/resume.ndjson`. Prompt is positional argv: the notes found no stdin
//   prompt mode in `opencode run --help`. Mode: `--agent plan` is documented in the
//   notes; `--agent build` is measured in `opencode debug agents` output on the dev PC
//   ("The default agent. Executes tools based on configured permissions."). No `--auto`
//   in either mode because it auto-approves permissions. Effort: no flag exists in
//   `opencode run --help` (measured); the `#variant` model suffix is not an effort
//   contract, so effort is ignored for this engine.
//
// cursor-agent: UNVERIFIED (not installed). Vendor docs: `-p` print mode,
//   `--output-format stream-json`, `--resume [chatId]`, `--model`. Mode: `--mode plan`
//   is documented read-only (plan/ask are the read-only modes; plan matches the
//   cross-engine intent). Build uses the default agent mode plus `--force`, which the
//   docs say is required for file edits in print mode; both unprobed. Effort: no flag,
//   the effort is baked into the model id per the docs, so effort is ignored.
fn builtin_specs() -> Vec<CliSpec> {
    vec![
        CliSpec {
            kind: EngineKind::Claude,
            command: "claude",
            capabilities: Capabilities {
                streaming_text: true,
                thinking: true,
                tool_calls: true,
                usage: true,
                exact_cost: true,
                resume: true,
                plan_usage: true,
                effort: true,
            },
            version_args: &["--version"],
            noninteractive: NonInteractiveMode::EngineArgs(&[
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
            ]),
            prompt: PromptMode::Argv { flag: None },
            resume: ResumeMode::EngineArgs(&[
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--resume",
                RESUME_PLACEHOLDER,
            ]),
            stream: StreamFormat::Ndjson,
            mode_args: ModeArgs {
                read_only: &["--permission-mode", "plan"],
                build: &["--permission-mode", "acceptEdits"],
            },
            model_args: &["--model", MODEL_PLACEHOLDER],
            effort_args: &["--effort", EFFORT_PLACEHOLDER],
            extra_env: &[],
            mcp: McpMode::InlineJson,
            plan_usage: PlanUsageMode::Unsupported,
        },
        CliSpec {
            kind: EngineKind::Codex,
            command: "codex",
            capabilities: Capabilities {
                streaming_text: true,
                thinking: false,
                tool_calls: true,
                usage: true,
                exact_cost: false,
                resume: true,
                plan_usage: false,
                effort: true,
            },
            version_args: &["--version"],
            noninteractive: NonInteractiveMode::EngineArgs(&[
                "exec",
                "--json",
                "--skip-git-repo-check",
            ]),
            prompt: PromptMode::Stdin {
                close_after_write: true,
            },
            resume: ResumeMode::EngineArgs(&[
                "exec",
                "resume",
                "--json",
                "--skip-git-repo-check",
                RESUME_PLACEHOLDER,
            ]),
            stream: StreamFormat::Ndjson,
            mode_args: ModeArgs {
                read_only: &["-c", "sandbox_mode=\"read-only\""],
                build: &["-c", "sandbox_mode=\"workspace-write\""],
            },
            model_args: &["-m", MODEL_PLACEHOLDER],
            effort_args: &["-c", "model_reasoning_effort=\"{effort}\""],
            extra_env: &[],
            mcp: McpMode::TomlConfig,
            plan_usage: PlanUsageMode::Unsupported,
        },
        CliSpec {
            kind: EngineKind::CursorAgent,
            command: "cursor-agent",
            capabilities: Capabilities {
                streaming_text: true,
                thinking: false,
                tool_calls: true,
                usage: false,
                exact_cost: false,
                resume: true,
                plan_usage: false,
                effort: false,
            },
            version_args: &["--version"],
            noninteractive: NonInteractiveMode::EngineArgs(&[
                "-p",
                "--output-format",
                "stream-json",
            ]),
            prompt: PromptMode::Argv { flag: None },
            resume: ResumeMode::EngineArgs(&[
                "-p",
                "--output-format",
                "stream-json",
                "--resume",
                RESUME_PLACEHOLDER,
            ]),
            stream: StreamFormat::Ndjson,
            mode_args: ModeArgs {
                read_only: &["--mode", "plan"],
                // `--force` is documented as required for file edits in print mode.
                // Unverified: the CLI is not installed on the dev PC.
                build: &["--force"],
            },
            model_args: &["--model", MODEL_PLACEHOLDER],
            effort_args: &[],
            extra_env: &[],
            mcp: McpMode::Unsupported,
            plan_usage: PlanUsageMode::Unsupported,
        },
        CliSpec {
            kind: EngineKind::Opencode,
            command: "opencode",
            capabilities: Capabilities {
                streaming_text: true,
                thinking: false,
                tool_calls: true,
                usage: true,
                exact_cost: true,
                resume: true,
                plan_usage: false,
                effort: false,
            },
            version_args: &["--version"],
            noninteractive: NonInteractiveMode::EngineArgs(&[
                "run",
                "--standalone",
                "--format",
                "json",
            ]),
            prompt: PromptMode::Argv { flag: None },
            resume: ResumeMode::EngineArgs(&[
                "run",
                "--standalone",
                "--format",
                "json",
                "--session",
                RESUME_PLACEHOLDER,
            ]),
            stream: StreamFormat::Ndjson,
            mode_args: ModeArgs {
                read_only: &["--agent", "plan"],
                build: &["--agent", "build"],
            },
            model_args: &["--model", MODEL_PLACEHOLDER],
            effort_args: &[],
            extra_env: &[],
            mcp: McpMode::EnvJson,
            plan_usage: PlanUsageMode::Unsupported,
        },
    ]
}

/// The data table of all CLI engines, keyed by kind.
pub struct CliRegistry {
    specs: BTreeMap<EngineKind, CliSpec>,
}

impl CliRegistry {
    /// The builtin table: claude, codex, cursor-agent, opencode.
    pub fn builtin() -> Self {
        CliRegistry {
            specs: builtin_specs().into_iter().map(|s| (s.kind, s)).collect(),
        }
    }

    /// A table built from explicit rows, one per kind (a later row replaces an earlier
    /// one). Used by tests that point an engine row at a fake engine.
    pub fn from_specs(specs: impl IntoIterator<Item = CliSpec>) -> Self {
        CliRegistry {
            specs: specs.into_iter().map(|s| (s.kind, s)).collect(),
        }
    }

    /// Every engine kind in the table.
    pub fn kinds(&self) -> impl Iterator<Item = EngineKind> + '_ {
        self.specs.keys().copied()
    }

    /// One row.
    pub fn spec(&self, kind: EngineKind) -> Option<&CliSpec> {
        self.specs.get(&kind)
    }

    /// Build the launch for one turn. No shell is ever part of the argv, except the
    /// documented hidden `cmd.exe /d /c` fallback for unrecognized batch shims, and that
    /// combination is rejected for argv prompts because `cmd` metacharacter quoting
    /// would make the prompt unsafe.
    pub fn build_launch(
        &self,
        kind: EngineKind,
        detected: &DetectedCli,
        req: &TurnRequest,
    ) -> Result<LaunchSpec, EngineError> {
        let spec = self
            .spec(kind)
            .ok_or(EngineError::Unsupported("engine not in the CLI registry"))?;

        let template = if req.resume.is_some() {
            match spec.resume {
                ResumeMode::Unsupported => {
                    return Err(EngineError::Unsupported("engine does not support resume"));
                }
                ResumeMode::EngineArgs(args) => args,
            }
        } else {
            match spec.noninteractive {
                NonInteractiveMode::EngineArgs(args) => args,
            }
        };

        let mut args: Vec<OsString> = Vec::new();
        let mut resume_substituted = req.resume.is_none();
        for part in template {
            if *part == RESUME_PLACEHOLDER {
                if let Some(token) = &req.resume {
                    args.push(OsString::from(token.as_str()));
                    resume_substituted = true;
                }
            } else {
                args.push(OsString::from(part));
            }
        }
        if !resume_substituted {
            return Err(EngineError::Config(
                "resume args template has no {resume} placeholder".to_string(),
            ));
        }

        let mode_args = match req.mode {
            crate::backend::TurnMode::ReadOnly => spec.mode_args.read_only,
            crate::backend::TurnMode::Build => spec.mode_args.build,
        };
        for part in mode_args {
            args.push(OsString::from(part));
        }

        if let Some(model) = &req.model {
            if forge_core::agent::ModelId::try_from(model.clone()).is_err() {
                return Err(EngineError::Config(
                    "model must be non-empty, at most 128 characters, contain no control characters, and not start with '-'".to_string(),
                ));
            }
            for part in spec.model_args {
                if *part == MODEL_PLACEHOLDER {
                    args.push(OsString::from(model));
                } else {
                    args.push(OsString::from(part));
                }
            }
        }

        if let Some(effort) = req.effort {
            for part in spec.effort_args {
                args.push(OsString::from(
                    part.replace(EFFORT_PLACEHOLDER, effort.as_str()),
                ));
            }
        }

        if let Some(mcp) = &req.mcp {
            match spec.mcp {
                McpMode::InlineJson => {
                    // Both options are variadic; `=<value>` keeps the value in one argv
                    // item so the positional prompt cannot be swallowed as another value.
                    args.push(OsString::from(format!(
                        "--mcp-config={}",
                        claude_mcp_json(mcp)
                    )));
                    args.push(OsString::from(format!(
                        "--allowedTools={}",
                        mcp.allowed_tools().join(",")
                    )));
                }
                McpMode::TomlConfig => {
                    args.push(OsString::from("-c"));
                    args.push(OsString::from(format!(
                        "mcp_servers.forge.command={}",
                        toml_basic_string(&mcp.exe.to_string_lossy())
                    )));
                    args.push(OsString::from("-c"));
                    let values = mcp
                        .server_args()
                        .iter()
                        .map(|arg| toml_basic_string(arg))
                        .collect::<Vec<_>>()
                        .join(",");
                    args.push(OsString::from(format!("mcp_servers.forge.args=[{values}]")));
                    args.push(OsString::from("-c"));
                    args.push(OsString::from("mcp_servers.forge.tool_timeout_sec=600"));
                    let tools = mcp.scope.tool_names();
                    let enabled = tools
                        .iter()
                        .map(|tool| toml_basic_string(tool))
                        .collect::<Vec<_>>()
                        .join(",");
                    args.push(OsString::from("-c"));
                    args.push(OsString::from(format!(
                        "mcp_servers.forge.enabled_tools=[{enabled}]"
                    )));
                    for tool in tools {
                        args.push(OsString::from("-c"));
                        args.push(OsString::from(format!(
                            "mcp_servers.forge.tools.{tool}.approval_mode=\"approve\""
                        )));
                    }
                }
                McpMode::EnvJson | McpMode::Unsupported => {}
            }
            if spec.mcp == McpMode::Unsupported {
                return Err(EngineError::Unsupported(
                    "engine has no supported per-turn MCP mechanism and cannot lead a pair",
                ));
            }
        }

        let uses_cmd_fallback = matches!(detected.program, ResolvedProgram::CmdShim { .. });
        let mut stdin = StdinPlan::Null;
        match spec.prompt {
            PromptMode::Stdin { close_after_write } => {
                let bytes = req.prompt.clone().into_bytes();
                stdin = if close_after_write {
                    StdinPlan::WriteThenClose(bytes)
                } else {
                    StdinPlan::WriteThenKeepOpen(bytes)
                };
            }
            PromptMode::Argv { flag } => {
                if uses_cmd_fallback {
                    return Err(EngineError::Unsupported(
                        "argv prompt through a cmd.exe batch fallback is unsafe",
                    ));
                }
                if req.prompt.encode_utf16().count() > MAX_ARGV_PROMPT_UTF16 {
                    return Err(EngineError::Config(format!(
                        "argv prompt is over {MAX_ARGV_PROMPT_UTF16} UTF-16 code units"
                    )));
                }
                if let Some(flag) = flag {
                    args.push(OsString::from(flag));
                    args.push(OsString::from(&req.prompt));
                } else if req.prompt.starts_with('-') {
                    // A positional prompt starting with `-` would be parsed as an option
                    // (`--dangerously-skip-permissions` would become a flag). A leading
                    // space keeps it positional and does not change what the model reads.
                    args.push(OsString::from(format!(" {}", req.prompt)));
                } else {
                    args.push(OsString::from(&req.prompt));
                }
            }
        }

        let (program, mut prefix) = match &detected.program {
            ResolvedProgram::Native { executable } => (executable.clone(), Vec::new()),
            ResolvedProgram::NodeScript { node, script, .. } => {
                (node.clone(), vec![script.clone().into_os_string()])
            }
            ResolvedProgram::CmdShim { shim } => (
                cmd_exe_path(),
                vec![
                    OsString::from("/d"),
                    OsString::from("/c"),
                    shim.clone().into_os_string(),
                ],
            ),
        };
        prefix.extend(args);

        let mut env: Vec<(OsString, OsString)> = spec
            .extra_env
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect();
        if let Some(mcp) = &req.mcp
            && spec.mcp == McpMode::EnvJson
        {
            // Documented OpenCode mechanism (v2 schema). On opencode 2.2.5 the local
            // probe accepted project config but did not show this env override in
            // `debug config`; see docs/plans/M2-engine-cli-notes.md before relying on it.
            env.push((
                OsString::from("OPENCODE_CONFIG_CONTENT"),
                OsString::from(opencode_mcp_json(mcp)),
            ));
        }

        Ok(LaunchSpec {
            program,
            args: prefix,
            env,
            stdin,
        })
    }
}

fn claude_mcp_json(mcp: &McpAttach) -> String {
    serde_json::json!({
        "mcpServers": {
            "forge": {
                "command": mcp.exe.to_string_lossy(),
                "args": mcp.server_args(),
            }
        }
    })
    .to_string()
}

fn opencode_mcp_json(mcp: &McpAttach) -> String {
    let mut command = vec![mcp.exe.to_string_lossy().into_owned()];
    command.extend(mcp.server_args());
    let permissions = mcp
        .scope
        .tool_names()
        .into_iter()
        .map(|tool| {
            serde_json::json!({
                "action": format!("forge_{tool}"),
                "resource": "*",
                "effect": "allow",
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "mcp": {
            "servers": {
                "forge": {
                    "type": "local",
                    "command": command,
                }
            }
        },
        "permissions": permissions,
    })
    .to_string()
}

/// Quote one string as a TOML basic string. Basic strings (not literal strings) are
/// used because they can represent both Windows backslashes and apostrophes.
fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            ch if ch < '\u{20}' => out.push_str(&format!("\\u{:04X}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// `cmd.exe` resolved through the system root, never through PATH or the working
/// directory, so a project-local `cmd.exe` cannot be picked up.
fn cmd_exe_path() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    PathBuf::from(root).join(r"System32\cmd.exe")
}

/// A fully built process launch. The fence owns the baseline environment and working
/// directory; this carries only what the engine adds.
pub struct LaunchSpec {
    /// The program to spawn.
    pub program: PathBuf,
    /// Arguments, including node prefix arguments for [`ResolvedProgram::NodeScript`].
    pub args: Vec<OsString>,
    /// Engine-specific environment additions only.
    pub env: Vec<(OsString, OsString)>,
    /// What happens with stdin.
    pub stdin: StdinPlan,
}

/// The stdin behavior of a launch.
pub enum StdinPlan {
    /// stdin is null.
    Null,
    /// Write the bytes, then close stdin.
    WriteThenClose(Vec<u8>),
    /// Write the bytes, keep stdin open.
    WriteThenKeepOpen(Vec<u8>),
}
