# M2 - Engines: plan

Author: architect · 2026-12-03 · Status: draft. The researcher owns exact CLI flags and stream examples in `docs/plans/M2-engine-cli-notes.md`. Places that need those facts say `research fills`.

## 1. Goal and acceptance criteria

Goal: Forge can drive `claude`, `codex`, `cursor-agent` and `opencode` as child processes, resume them, interrupt their whole process tree, enforce idle and ceiling timeouts, and turn every output stream into one typed event stream. Optional Anthropic API, OpenAI API and Ollama backends implement the same backend trait for cheap jobs.

ROADMAP M2, verbatim:
- Detect `claude`, `codex`, `cursor-agent`, `opencode` (+ versions) like TreeBoss; registry builds argv/env; NDJSON stream parsers per engine; resume; interrupt (process group / job object); idle + ceiling timeouts; usage/cost capture; plan-usage readers where the CLI exposes them.
- Optional API-key and Ollama backends behind the same trait (for cheap jobs).
- **Accept:** recorded-stream fixtures per engine parse into identical event sequences (insta snapshots); a live smoke test (`--ignored`) runs a trivial prompt on each installed engine; interrupt leaves no orphan processes (test).

The user added one more acceptance item in HANDOFF: a real engine that starts a subagent or shell must not show a console window.

Criterion to proof:

| Criterion | Test or evidence | Slice |
|---|---|---|
| detect CLIs and versions | `detects_fake_cli_and_caches_version`, `version_cache_invalidates_when_target_changes` | A |
| registry builds argv and env through `ProcessFence` | `registry_builds_launch_without_a_shell`, `command_new_is_only_used_by_the_fence_os_and_client` | A, B |
| NDJSON parsers produce one event model | `<engine>_fixture_parses_snapshot`, `fixtures_parse_to_same_canonical_sequence` | C |
| resume | `session_resume_token_is_captured`, `resume_token_round_trips_into_launch_spec`, live smoke where supported | A, C |
| interrupt leaves no orphans | `interrupt_leaves_no_orphan_processes` | B |
| idle and ceiling timeouts | `idle_timeout_finishes_once`, `ceiling_timeout_finishes_once` | B |
| usage and cost capture | `usage_is_cumulative_and_cost_is_exact`, parser snapshots, API backend stream tests | C, D |
| plan usage where exposed | `<engine>_plan_usage_fixture_parses`, `unsupported_engine_has_no_plan_reader` | D |
| live smoke on installed engines | `live_smoke_<engine>` with `#[ignore]` | C |
| real engine grandchild has no visible console | `real_engine_tool_grandchild_has_no_visible_console` with `#[ignore]` | C |
| API-key and Ollama backends share the trait | `api_and_ollama_backends_are_dyn_backend_objects`, mock-server stream tests | D |

Not in M2: agentic UI, Hydra, MCP tools, new daemon IPC requests, the Vault, settings pages, engine installation, checkpointing, and persistent detection cache. M2 must not install any missing CLI.

## 2. Design in one page

**Data shape.** `forge-core::engine` owns the stable domain model: `EngineKind`, opaque `EngineSessionId` and `ResumeToken`, `EngineEvent`, `TokenUsage`, `PlanUsage`, `TurnEnd`, and timeout kinds. These types cross process, network, store, IPC and UI boundaries, so they belong in `forge-core`, not in `forge-engines`. `EngineEvent` uses Serde's tagged enum form with snake-case variant names. A store event uses kind `engine.<variant>` and the serialized `EngineEvent` as its payload.

`forge-engines` owns everything that produces those events: detection, executable resolution, launch construction, process supervision, stream parsers, API backends and plan-usage readers. The daemon and UI consume only `forge-core::engine` types. They do not depend on parser or HTTP types.

**One turn, one state machine.** A backend starts a `Turn`. Internally the turn moves `Starting -> Running -> Ended(TurnEnd)`. `TurnEnd` is one of `Completed`, `Interrupted`, `TimedOut` or `Failed`. `Completed` means the engine or HTTP exchange ended by itself and preserves its exit code when one exists, including a nonzero code. `Failed` means Forge could not complete the exchange, for example a fatal stream parse error or lost pipe. The runner owns every transition. `interrupt` is idempotent. Every started turn emits exactly one terminal `EngineEvent::Exited`, even when the process or HTTP stream fails after startup. A failure before startup returns `Err` from `start_turn` and creates no half-open turn.

**Common event stream.** Parsers normalize engine output into these facts: session started, assistant text delta or final text, thinking delta or final text, tool call start, tool call end, cumulative token usage, plan usage, recoverable or fatal error, and exit. A delta is a chunk. A final text event is the complete text for that message, so a consumer can replace the assembled deltas rather than append the final event. Tool input and output are bounded `ToolSummary` values, not full tool payloads. The parser boundary truncates them to 500 Unicode scalar values. This keeps secrets and large files out of the event log. Usage is cumulative within a turn where the source exposes enough data to make it cumulative. Cost uses integer microdollars. No backend estimates a cost it does not know.

Recorded CLI streams do not chunk text in the same way. The acceptance comparison therefore uses `canonical_events`: consecutive text deltas are coalesced, volatile engine session ids and tool ids are masked, and events are compared semantically. Each parser still has a full insta snapshot with volatile fields redacted. `fixtures_parse_to_same_canonical_sequence` is the cross-engine identity check.

**Backend trait.** The trait is async in effect but object safe without `async-trait`. Methods return boxed futures. CLI, API-key and Ollama implementations all produce the same `Turn` shape: an event receiver, a clonable `TurnControl`, and a completion receiver. `wait` borrows the turn rather than consuming it, so a caller can still drain every queued event after completion. Tokio is the runtime because the daemon already uses Tokio.

**Registry and detection.** `CliRegistry` is a data table keyed by `EngineKind`, not a chain of conditionals spread across modules. A `CliSpec` records the command name, non-interactive mode, prompt transport, resume mode, stream format, version arguments, extra environment, and plan-usage capability. The exact flag values are marked `research fills` until `M2-engine-cli-notes.md` lands.

Detection scans `PATH` itself. It never invokes a shell. On Windows it honors `PATHEXT` order. A real `.exe` runs directly. A recognized npm `.cmd` or `.bat` shim is unwrapped to its Node entry point and run as `node.exe <script>`. If the shim is not recognized, the fallback is the hidden-console `cmd.exe /d /c` path, because a batch file cannot be created directly by `CreateProcessW`. PowerShell shims are never executed. On macOS the resolver requires an executable file and uses the kernel shebang behavior. Detection runs `<cli> --version` or the researched equivalent through `ProcessFence`, with a 5 second timeout. Results are cached in memory by resolved path, target path, size and mtime. M2 has no persistent cache file.

**Prompt transport.** Stdin is the default because Windows command lines are limited to about 32767 UTF-16 code units and because argv can expose text to local process inspection. `PromptMode::Argv` exists only for an engine whose non-interactive mode requires it. The registry rejects an argv prompt over 30000 UTF-16 code units instead of relying on the OS error. No engine launch uses `sh`, `bash`, PowerShell, or `cmd` except the documented batch-file fallback. A launch that combines the `cmd` fallback with an argv prompt is rejected, because `cmd` metacharacter quoting would make the prompt unsafe. That combination needs a researched engine-specific solution before it is allowed.

**Process containment.** Every engine process is spawned through `ProcessFence`. On Windows the runner uses a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. The child is assigned at process creation with `PROC_THREAD_ATTRIBUTE_JOB_LIST`, which avoids the race in post-spawn `AssignProcessToJobObject`. This needs a manual `CreateProcessW` path inside `forge-paths/src/os.rs` because `std::process::Command` cannot set extended process attributes. Windows 10 and Windows 11 support the attribute. All new unsafe FFI stays in `os.rs` under D32.

On macOS the child starts in its own process group with `process_group(0)`. Interrupt sends `SIGTERM` to the negative process group id, waits for the configured grace period, then sends `SIGKILL`. On Windows interrupt terminates the Job Object. There is no reliable graceful Ctrl+C injection for a hidden-console arbitrary child on Windows, so correctness favors tree cleanup over a graceful signal. This does not conflict with D30: the daemon still breaks away from the UI's job where allowed, while each engine gets its own child job inside the daemon.

The Job Object handle stays open while the turn runs. Closing the last handle kills the tree by design. A turn is the owner of its process tree in M2. If an engine leaves a helper behind after the main process exits, Forge kills that helper when the turn ends. A later dev-server feature must start long-lived servers as explicit Forge-managed processes, not as accidental engine grandchildren.

**Timeouts.** `TimeoutPolicy` has `idle`, `ceiling` and `kill_grace`. Idle resets when stdout or stderr produces bytes, not only when a line parses. Ceiling is total turn wall time. The runner enforces both in one place. The proposed defaults are 10 minutes idle, 4 hours ceiling and 2 seconds kill grace. Every turn can override them.

**Reader limits.** One stdout line may be at most 8 MiB. Oversize input produces an error event and ends the stream as failed. Stderr is drained concurrently into an 64 KiB ring buffer so a noisy child cannot deadlock on a full pipe. Stderr is diagnostic context for errors, never a second event protocol.

**Daemon boundary.** M2 does not add IPC requests. `forge-core::engine` still provides `EngineEvent::to_new_event(session)` so the M3 turn service can publish each engine event to the daemon hub without inventing a second mapping. When M3 starts real turns, the daemon holds one `BusyCounter::guard` per running turn so the idle daemon does not exit under active work. This keeps M2 small and leaves protocol design to the milestone that has a real client.

**API-key and Ollama backends.** M2 reads keys only from explicit constructor input or from `ANTHROPIC_API_KEY` and `OPENAI_API_KEY`. `ApiKey` redacts `Debug`, is never serialized, is never written to the store, and is stripped from error messages. The Vault does not exist yet, so M2 never persists a key. HTTP uses `reqwest` with rustls and streaming. Anthropic and OpenAI use SSE parsers. Ollama uses NDJSON from `/api/chat`. Ollama accepts only loopback endpoints: `localhost`, `127.0.0.1`, or `::1`. Construction performs no network call. Only `start_turn` or an explicit health check performs network I/O, and only after the user configured that backend.

**Plan usage.** A plan-usage reader is optional per CLI. It runs the researched CLI command through the same resolver, fence and timeout rules, parses the text or JSON at the boundary, and returns typed `PlanUsage`. An engine without a documented reader returns `None`; Forge never scrapes account pages or guesses quota numbers.

## 3. New decisions for DECISIONS.md

| # | Decision | Why |
|---|---|---|
| D43 | Common engine domain types live in `forge-core::engine`; production machinery lives in `forge-engines`. | Store, IPC, daemon and UI need one stable event schema without depending on process or HTTP implementation details. |
| D44 | `EngineEvent` is Serde-tagged snake-case; a store event uses kind `engine.<variant>` and the event JSON as payload. | One mapping is enough for live streaming, persistence and later IPC replay. |
| D45 | `EngineSessionId` and `ResumeToken` are opaque newtypes, distinct from Forge `SessionId`. | The compiler prevents mixing a Forge session with engine-specific resume state. |
| D46 | Backend methods return boxed futures instead of using `async-trait`. | The trait stays object safe with no extra dependency. |
| D47 | A turn has one state machine and exactly one terminal `Exited` event; `interrupt` is idempotent. | Retries, races and timeouts cannot produce two terminal states or scattered boolean state. |
| D48 | Prompts use stdin by default; argv is a per-engine fallback capped at 30000 UTF-16 code units. | Stdin avoids Windows argv limits and reduces exposure in local process inspection. |
| D49 | Windows npm shims are resolved without a shell where the shim format is recognized; unrecognized batch shims use hidden-console `cmd.exe /d /c` as the only shell fallback, and `cmd` plus an argv prompt is rejected. | `.cmd` files cannot be spawned directly, but most npm shims can be reduced to `node.exe` plus a script. The rejection avoids unsafe `cmd` metacharacter quoting. |
| D50 | Windows engine trees use creation-time Job Object assignment with `PROC_THREAD_ATTRIBUTE_JOB_LIST` and `KILL_ON_JOB_CLOSE`; macOS uses process groups. | Creation-time assignment removes the post-spawn race that can orphan grandchildren. |
| D51 | Interrupt terminates the job on Windows and uses `SIGTERM`, grace, then `SIGKILL` on the process group on macOS. | Windows has no reliable graceful interrupt for an arbitrary hidden-console child; tree cleanup is the hard requirement. |
| D52 | A turn owns its process tree, including grandchildren left after the main engine exits. | This is the only simple rule that prevents accidental orphans. Long-lived dev servers need an explicit later feature. |
| D53 | Timeouts live only in the process or stream runner. Idle means no output bytes; ceiling means total wall time. | One owner prevents contradictory timeout behavior across backends. |
| D54 | CLI version detection is cached in memory by executable and target file metadata, never in a persistent M2 file. | Detection is cheap, and file metadata invalidation avoids stale cache complexity. |
| D55 | Stream parsers are pure state machines at the boundary. Unknown items are ignored with tracing; malformed input becomes typed error events; fatal parser errors end the turn. | Engine output is untyped external data. Pure parsers are snapshot-testable without processes. |
| D56 | Cost uses integer microdollars and token fields are optional only when the source omits them. | Floating-point cost loses precision, and Forge must not invent missing usage data. |
| D57 | M2 adds no daemon IPC requests. It adds only the tested `EngineEvent` to `NewEvent` mapping. | No real M2 client can start a turn through IPC, so protocol surface would be speculative. |
| D58 | API keys in M2 come only from explicit constructor input or environment variables, inside a redacted non-serializing `ApiKey` type. | The Vault is later. Keys must not reach logs, events, prompts, test fixtures or the store. |
| D59 | Ollama endpoints are loopback-only. | Ollama is the local-model backend; a remote HTTP endpoint would be a different trust decision. |
| D60 | Cross-engine fixture equality means canonical semantic equality after coalescing adjacent text deltas and masking volatile ids. | Engines chunk identical text differently; raw event equality would test chunking accidents rather than behavior. |

## 4. Dependencies

Slice A adds every dependency once so parallel slices never edit the same Cargo files.

Root workspace additions or changes:

```toml
# tokio needs no new feature. Process I/O uses std process types inside spawn_blocking.
reqwest = { version = "0.13.5", default-features = false, features = ["rustls", "json", "stream"] } # MIT OR Apache-2.0
futures-util = "0.3.34"  # MIT OR Apache-2.0
libc = "0.2.191"          # MIT OR Apache-2.0, target cfg(unix) only
```

`windows-sys` gains the feature `Win32_System_JobObjects`. Existing features already cover console, threading, pipes, foundation and storage needed by the process work. The implementer may add the smallest missing `windows-sys` feature if the compiler proves one is needed, with the licence unchanged.

Per-crate direct dependencies:

| Crate | Additions |
|---|---|
| `forge-core` | none beyond existing `serde`, `serde_json`, `thiserror`; `insta` stays dev-only |
| `forge-paths` | `libc` under `cfg(unix)`; existing `windows-sys` under Windows |
| `forge-engines` | `forge-core`, `forge-paths`, `tokio`, `serde`, `serde_json`, `thiserror`, `tracing`, `reqwest`, `futures-util`; dev: `insta` |
| `forge-daemon` | no M2 dependency change |

Rejected: `async-trait` (boxed futures suffice), `nix` (`libc::kill` is the only Unix call needed), `secrecy` (the environment already exposes the key to the process, and a redacted newtype covers Forge-owned copies), `shell-words` (no shell command lines), `which` (PATHEXT and npm shim logic are Forge-specific), `uuid` and `chrono` (D37).

## 5. Public API sketch

Signatures are contracts for the implementers, not literal final formatting.

### `forge-core::engine`

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    Claude,
    Codex,
    CursorAgent,
    Opencode,
    AnthropicApi,
    OpenAiApi,
    Ollama,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EngineSessionId(String);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResumeToken(String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolSummary(String);

impl ToolSummary {
    pub const MAX_CHARS: usize = 500;
    pub fn truncate(input: &str) -> Self;
    pub fn as_str(&self) -> &str;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum EngineEvent {
    SessionStarted {
        engine: EngineKind,
        session_id: EngineSessionId,
        resume: Option<ResumeToken>,
        model: Option<String>,
    },
    TextDelta { text: String },
    TextFinal { text: String },
    ThinkingDelta { text: String },
    ThinkingFinal { text: String },
    ToolCallStarted {
        id: String,
        name: String,
        input_summary: ToolSummary,
    },
    ToolCallEnded {
        id: String,
        is_error: bool,
        output_summary: Option<ToolSummary>,
    },
    Usage { usage: TokenUsage },
    PlanUsage { usage: PlanUsage },
    Error {
        kind: EngineErrorKind,
        message: String,
        recoverable: bool,
    },
    Exited { outcome: TurnEnd },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TokenUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub cost_usd_micros: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanUsage {
    pub engine: EngineKind,
    pub captured_at_ms: UnixMs,
    pub windows: Vec<PlanWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanWindow {
    pub name: String,
    pub used_percent: Option<u8>,
    pub used_units: Option<u64>,
    pub limit_units: Option<u64>,
    pub unit: Option<String>,
    pub resets_at_ms: Option<UnixMs>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutKind { Idle, Ceiling }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineErrorKind {
    Spawn,
    Io,
    StreamMalformed,
    StreamTooLarge,
    Process,
    Timeout,
    Interrupted,
    Auth,
    RateLimited,
    BackendUnavailable,
    Unsupported,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "snake_case")]
pub enum TurnEnd {
    Completed { exit_code: Option<i32> },
    Interrupted,
    TimedOut { kind: TimeoutKind },
    Failed { kind: EngineErrorKind },
}

impl EngineEvent {
    pub fn store_kind(&self) -> &'static str;
    pub fn to_new_event(&self, session: crate::SessionId) -> crate::NewEvent;
}
```

### `forge-engines` shared contract

```rust
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

pub trait EngineBackend: Send + Sync {
    fn kind(&self) -> EngineKind;
    fn capabilities(&self) -> Capabilities;
    fn start_turn<'a>(&'a self, req: TurnRequest) -> BoxFuture<'a, Result<Turn, EngineError>>;
    fn read_plan_usage<'a>(&'a self) -> BoxFuture<'a, Result<Option<PlanUsage>, EngineError>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub streaming_text: bool,
    pub thinking: bool,
    pub tool_calls: bool,
    pub usage: bool,
    pub exact_cost: bool,
    pub resume: bool,
    pub plan_usage: bool,
}

#[derive(Debug, Clone)]
pub struct TurnRequest {
    pub prompt: String,
    pub model: Option<String>,
    pub resume: Option<ResumeToken>,
    pub timeouts: TimeoutPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutPolicy {
    pub idle: std::time::Duration,
    pub ceiling: std::time::Duration,
    pub kill_grace: std::time::Duration,
}

pub struct Turn { /* receiver, completion, control */ }

impl Turn {
    pub fn control(&self) -> TurnControl;
    pub async fn next_event(&mut self) -> Option<EngineEvent>;
    pub async fn wait(&mut self) -> Result<TurnEnd, EngineError>;
}

#[derive(Clone)]
pub struct TurnControl { /* command sender plus state watch */ }

impl TurnControl {
    pub fn interrupt(&self);
    pub fn phase(&self) -> TurnPhase;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnPhase {
    Starting,
    Running,
    Ended(TurnEnd),
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("engine paths: {0}")]
    Paths(#[from] forge_paths::PathsError),
    #[error("spawn: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("process: {0}")]
    Process(String),
    #[error("parse: {0}")]
    Parse(String),
    #[error("http: {0}")]
    Http(String),
    #[error("configuration: {0}")]
    Config(String),
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}
```

`EngineError::Http` must store a sanitized message. Backend implementations build it without the Authorization header, API key, request body or full response body.

### Detection and resolution

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedProgram {
    Native { executable: std::path::PathBuf },
    NodeScript { node: std::path::PathBuf, script: std::path::PathBuf, shim: std::path::PathBuf },
    CmdShim { shim: std::path::PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedCli {
    pub kind: EngineKind,
    pub command: &'static str,
    pub program: ResolvedProgram,
    pub version: String,
    pub detected_at_ms: UnixMs,
}

#[derive(Debug, Default)]
pub struct DetectionReport {
    pub found: std::collections::BTreeMap<EngineKind, DetectedCli>,
    pub failures: Vec<DetectionFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionFailure {
    pub kind: EngineKind,
    pub command: &'static str,
    pub reason: String,
}

pub struct CliDetector { /* fence, version timeout, memory cache */ }

impl CliDetector {
    pub fn new(fence: ProcessFence) -> Self;
    pub async fn detect_all(&mut self, registry: &CliRegistry) -> DetectionReport;
    pub async fn detect_one(&mut self, spec: &CliSpec) -> Option<DetectedCli>;
}

// Pure, testable resolution. Detection supplies real PATH and PATHEXT.
pub fn resolve_command_windows(
    command: &str,
    path: &std::ffi::OsStr,
    pathext: &std::ffi::OsStr,
    file_exists: &dyn Fn(&std::path::Path) -> bool,
) -> Option<ResolvedProgram>;

pub fn resolve_command_unix(
    command: &str,
    path: &std::ffi::OsStr,
    is_executable: &dyn Fn(&std::path::Path) -> bool,
) -> Option<ResolvedProgram>;
```

The npm-shim unwrap parser is pure. It takes shim text and returns a script path only for patterns it recognizes exactly. Anything else stays `CmdShim`.

### Registry and launch construction

```rust
pub struct CliRegistry { /* BTreeMap<EngineKind, CliSpec> */ }

impl CliRegistry {
    pub fn builtin() -> Self;
    pub fn kinds(&self) -> impl Iterator<Item = EngineKind> + '_;
    pub fn spec(&self, kind: EngineKind) -> Option<&CliSpec>;
    pub fn build_launch(
        &self,
        kind: EngineKind,
        detected: &DetectedCli,
        req: &TurnRequest,
    ) -> Result<LaunchSpec, EngineError>;
}

pub struct CliSpec {
    pub kind: EngineKind,
    pub command: &'static str,
    pub capabilities: Capabilities,
    pub version_args: &'static [&'static str],
    pub noninteractive: NonInteractiveMode,   // research fills exact flags
    pub prompt: PromptMode,                   // research fills stdin details
    pub resume: ResumeMode,                   // research fills exact flags
    pub stream: StreamFormat,
    pub extra_env: &'static [(&'static str, &'static str)],
    pub plan_usage: PlanUsageMode,            // research fills command or unsupported
}

pub enum PromptMode {
    Stdin { close_after_write: bool },
    Argv { flag: Option<&'static str> },
}

pub enum ResumeMode {
    Unsupported,
    EngineArgs,       // research fills exact representation
}

pub enum StreamFormat { Ndjson }

pub enum NonInteractiveMode { EngineArgs }   // research fills exact representation

pub enum PlanUsageMode { Unsupported, EngineCommand } // research fills exact representation

pub struct LaunchSpec {
    pub program: std::path::PathBuf,
    pub args: Vec<std::ffi::OsString>,
    pub env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    pub stdin: StdinPlan,
}

pub enum StdinPlan {
    Null,
    WriteThenClose(Vec<u8>),
    WriteThenKeepOpen(Vec<u8>),
}
```

`LaunchSpec.args` includes node prefix arguments when `ResolvedProgram::NodeScript` needs them. `LaunchSpec.env` contains only engine-specific additions. `ProcessFence` owns the baseline environment and working directory. The registry never mutates the fence.

### Stream parsers

```rust
pub trait StreamParser: Send + 'static {
    fn feed_line(&mut self, line: &[u8]) -> Result<Vec<EngineEvent>, ParseError>;
    fn finish(&mut self) -> Result<Vec<EngineEvent>, ParseError>;
}

pub type ParserFactory = fn() -> Box<dyn StreamParser>;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(String);

pub fn parser_for(kind: EngineKind) -> Option<ParserFactory>;

pub mod claude_parser;       // research fills exact event mapping
pub mod codex_parser;        // research fills exact event mapping
pub mod cursor_agent_parser; // research fills exact event mapping
pub mod opencode_parser;     // research fills exact event mapping

pub fn canonical_events(events: &[EngineEvent]) -> Vec<CanonicalEvent>;
```

`canonical_events` is `#[doc(hidden)]`. It exists for acceptance tests and does not belong to the user-facing API.

### Process runner and OS process tree API

`forge-paths::os` additions, with the unsafe implementation owned by slice B:

```rust
pub struct ProcessSpec {
    pub program: std::ffi::OsString,
    pub args: Vec<std::ffi::OsString>,
    pub env_overrides: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    pub cwd: std::path::PathBuf,
    pub stdin: StdioMode,
    pub stdout: StdioMode,
    pub stderr: StdioMode,
}

pub enum StdioMode { Null, Pipe }

pub struct SpawnedProcess { /* process handle plus pipe ends */ }

impl SpawnedProcess {
    pub fn id(&self) -> u32;
    pub fn take_stdin(&mut self) -> Option<std::fs::File>;
    pub fn take_stdout(&mut self) -> Option<std::fs::File>;
    pub fn take_stderr(&mut self) -> Option<std::fs::File>;
    pub fn try_wait(&mut self) -> std::io::Result<Option<ProcessExit>>;
    pub fn wait(&mut self) -> std::io::Result<ProcessExit>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

pub struct TreeControl { /* Windows job handle or Unix process-group id */ }

impl TreeControl {
    pub fn terminate(&mut self) -> std::io::Result<()>;
    pub fn kill(&mut self) -> std::io::Result<()>;
}

pub fn spawn_in_process_tree(spec: &ProcessSpec) -> std::io::Result<(SpawnedProcess, TreeControl)>;
```

Windows implements `spawn_in_process_tree` with manual `CreateProcessW`, owner pipes, `CREATE_NO_WINDOW` and `PROC_THREAD_ATTRIBUTE_JOB_LIST`. macOS implements it with `std::process::Command::process_group(0)` because no extended attributes are needed. `env_overrides` overlays the inherited parent environment in both implementations. Neither implementation exposes a shell or an `env_clear` mode in M2. Both implementations produce the same safe public type.

`forge-engines` runner:

```rust
#[derive(Clone)]
pub struct ProcessRunner { /* fence */ }

impl ProcessRunner {
    pub fn new(fence: ProcessFence) -> Self;
    pub async fn run(
        &self,
        spec: LaunchSpec,
        parser: Box<dyn StreamParser>,
        timeouts: TimeoutPolicy,
    ) -> Result<Turn, EngineError>;
}
```

The runner writes stdin, closes or keeps it open as requested, drains stdout and stderr concurrently, feeds complete lines to the parser, emits events, owns timeout state, and terminates the tree exactly once. Pipe reads and blocking waits run in `tokio::task::spawn_blocking` threads that send lines through tokio channels. The design does not use `tokio::fs::File` for anonymous pipes, because that type is for filesystem files and is not a portable pipe abstraction. This costs at most three blocking threads per engine process and keeps the Windows manual-spawn pipe handles simple.

### CLI backend

Slice C owns this thin composition after the parser modules and runner API both exist:

```rust
pub struct CliBackend {
    kind: EngineKind,
    detected: DetectedCli,
    registry: CliRegistry,
    runner: ProcessRunner,
}

impl CliBackend {
    pub fn new(kind: EngineKind, detected: DetectedCli, registry: CliRegistry, runner: ProcessRunner) -> Result<Self, EngineError>;
}

impl EngineBackend for CliBackend { /* start_turn builds LaunchSpec and parser, then runs */ }
```

### API-key and Ollama backends

```rust
pub struct ApiKey(String); // Debug prints ApiKey(<redacted>); no Serialize impl

impl ApiKey {
    pub fn from_env(var: &'static str) -> Result<Self, EngineError>;
    pub fn explicit(value: impl Into<String>) -> Self;
    pub(crate) fn expose(&self) -> &str;
}

pub struct AnthropicBackend { /* client, key, model, endpoint */ }
pub struct OpenAiBackend { /* client, key, model, endpoint */ }
pub struct OllamaBackend { /* client, model, loopback endpoint */ }

impl AnthropicBackend {
    pub fn from_env(model: impl Into<String>) -> Result<Self, EngineError>;
    pub fn with_endpoint(key: ApiKey, model: String, endpoint: &str) -> Result<Self, EngineError>; // tests use local mock
}

impl OpenAiBackend {
    pub fn from_env(model: impl Into<String>) -> Result<Self, EngineError>;
    pub fn with_endpoint(key: ApiKey, model: String, endpoint: &str) -> Result<Self, EngineError>;
}

impl OllamaBackend {
    pub fn new(model: impl Into<String>) -> Result<Self, EngineError>; // default http://127.0.0.1:11434
    pub fn with_endpoint(model: String, endpoint: &str) -> Result<Self, EngineError>; // loopback only
}

impl EngineBackend for AnthropicBackend {}
impl EngineBackend for OpenAiBackend {}
impl EngineBackend for OllamaBackend {}
```

Resume for API backends is honest. If conversation reconstruction is not part of M2, `capabilities.resume` is false and a request with `resume` returns `Unsupported`. Ollama has no cost. Anthropic or OpenAI cost is emitted only when the API response includes it or a documented local price table is added later. M2 does not invent prices.

## 6. File layout and ownership

Slice A creates the empty implementation files for B, C and D in its scaffold commit, then never touches them again. This is deliberate. `lib.rs` can declare every module once, while each later file has exactly one writer.

```text
crates/forge-core/
  src/engine.rs                    A
  src/lib.rs                       A, only adds pub mod engine
  tests/engine_events.rs           A

crates/forge-paths/
  src/os.rs                        B for all M2 additions
  src/fence.rs                     B, only adds conversion toward ProcessSpec if needed
  tests/no_console.rs              B, only updates the Command::new allow-list and scan rules
  tests/process_tree.rs            B

crates/forge-engines/
  Cargo.toml                       A
  src/lib.rs                       A
  src/error.rs                     A
  src/backend.rs                   A
  src/stream_parser.rs             A
  src/detect.rs                    A
  src/resolve.rs                   A
  src/registry.rs                  A
  src/runner.rs                    B
  src/runner_lines.rs              B
  src/bin/forge-fake-engine.rs     B
  src/cli_backend.rs               C
  src/parser.rs                    C
  src/parse_claude.rs              C
  src/parse_codex.rs             C
  src/parse_cursor_agent.rs        C
  src/parse_opencode.rs            C
  src/canonical.rs                 C
  src/api_key.rs                   D
  src/sse.rs                       D
  src/backend_anthropic.rs         D
  src/backend_openai.rs            D
  src/backend_ollama.rs            D
  src/plan_usage.rs                D
  tests/detect.rs                  A
  tests/resolve.rs                 A
  tests/registry.rs                A
  tests/process_runner.rs          B
  tests/process_timeouts.rs        B
  tests/orphans.rs                 B
  tests/parsers.rs                 C
  tests/live_smoke.rs              C
  tests/real_engine_console.rs     C
  tests/api_backends.rs            D
  tests/plan_usage.rs              D
  tests/fixtures/<engine>/**       researcher first, then C owns parser use
  tests/snapshots/**               C and D, separated by test file prefix
```

## 7. Slices and merge order

```text
A contract, detection, registry     merge first
B process runner                    parallel after A
C parsers, CLI composition          parallel after A; merge B into C before final glue, merge last
D API, Ollama, plan usage           parallel after A; merge after A in any order before C or after B
T test-engineer -> security-auditor (processes and secrets) -> local-first-guard -> fixes -> docs-keeper
```

| Slice | Owns exclusively | Adds deps | Done when | Command |
|---|---|---|---|---|
| A | root `Cargo.toml`, `Cargo.lock`, `crates/forge-core/src/{engine.rs,lib.rs}`, `crates/forge-core/tests/engine_events.rs`, `crates/forge-engines/Cargo.toml`, `crates/forge-engines/src/{lib.rs,error.rs,backend.rs,stream_parser.rs,detect.rs,resolve.rs,registry.rs}`, empty downstream module files, `tests/{detect.rs,resolve.rs,registry.rs}` | all deps in section 4 | event snapshots stable; detection and resolver tests pass; registry rejects argv overflow; workspace compiles with empty downstream modules | `cargo nextest run -p forge-core -p forge-engines` |
| B | `forge-paths/src/{os.rs,fence.rs}`, `forge-paths/tests/{process_tree.rs,no_console.rs}`, `forge-engines/src/{runner.rs,runner_lines.rs}`, `src/bin/forge-fake-engine.rs`, `tests/{process_runner.rs,process_timeouts.rs,orphans.rs}` | none | runner tests pass with a fake parser; interrupt orphan test passes on Windows; Unix code has the process-group twin; no console scans pass | `cargo nextest run -p forge-paths -p forge-engines` |
| C | `forge-engines/src/{cli_backend.rs,parser.rs,parse_claude.rs,parse_codex.rs,parse_cursor_agent.rs,parse_opencode.rs,canonical.rs}`, `tests/{parsers.rs,live_smoke.rs,real_engine_console.rs}`, fixture-use tests and C-owned snapshots | none | every fixture snapshot passes; canonical sequences match across engines; CLI backend composes registry, parser and runner; ignored live tests are written | `cargo nextest run -p forge-engines` |
| D | `forge-engines/src/{api_key.rs,sse.rs,backend_anthropic.rs,backend_openai.rs,backend_ollama.rs,plan_usage.rs}`, `tests/{api_backends.rs,plan_usage.rs}`, D-owned snapshots | none | mock-server streams produce common events; key redaction and loopback validation pass; plan-usage fixtures parse; backends are usable as `dyn EngineBackend` | `cargo nextest run -p forge-engines` |

Merge sequence detail:

1. Merge A after review of the contract. Do not start B, C or D from an older commit.
2. Start B, C and D in worktrees from the merged A commit.
3. Merge D whenever green. It is independent.
4. Merge B when green. C then merges `main` into its worktree and writes only the final composition in `cli_backend.rs` and the integration tests.
5. Merge C last. Run the forge-engines tests, fmt, clippy and deny.
6. Run one security-auditor pass focused on process containment, shim resolution, secrets and network boundaries. Run local-first-guard. Fix once.

## 8. Tests to write

Scratch stays under `env!("CARGO_TARGET_TMPDIR")` or `G:\Forge\.tmp`, never OS temp.

### Slice A

- `engine_event_json_snapshot` and `turn_end_json_snapshot` with insta.
- `tool_summary_truncates_at_500_chars_without_splitting_unicode`.
- `engine_event_to_store_event_uses_session_topic_and_engine_kind`.
- `windows_path_resolution_prefers_pathext_order`.
- `windows_npm_cmd_shim_unwraps_node_script` using fixture shim text.
- `windows_unknown_cmd_shim_uses_cmd_fallback`.
- `windows_powershell_shim_is_not_executable`.
- `unix_resolution_requires_executable_bit`.
- `detects_fake_cli_and_caches_version` with fake executables in a temp PATH.
- `version_cache_invalidates_when_target_changes`.
- `version_command_timeout_is_a_detection_failure`.
- `registry_builds_launch_without_a_shell`.
- `registry_prefers_stdin_prompt`.
- `registry_rejects_argv_prompt_over_30000_utf16_units`.
- `resume_token_round_trips_into_launch_spec`.
- `engine_env_additions_do_not_replace_fenced_temp_vars` unless the researched CLI contract requires a documented exception.

### Slice B

- `spawned_process_pipes_are_available_on_both_oses`.
- `runner_emits_parser_events_in_order`.
- `runner_writes_stdin_then_closes_it`.
- `runner_stderr_is_bounded_and_does_not_deadlock` with a child that writes more than 64 KiB to stderr.
- `runner_stdout_line_over_8_mib_fails_the_turn`.
- `idle_timeout_finishes_once`.
- `ceiling_timeout_finishes_once`.
- `interrupt_is_idempotent_and_finishes_once`.
- `runner_drop_terminates_live_tree` best effort.
- `interrupt_leaves_no_orphan_processes`: `forge-fake-engine` spawns a grandchild, writes both pids to files and sleeps. The test interrupts the parent, waits for exit, and checks both pids with `os::process_alive`.
- `child_is_in_job_before_it_can_run` on Windows if a testable query is exposed internally; otherwise the orphan test is the behavioral proof.
- `faked_engine_grandchild_console_is_not_visible` using the existing console probe pattern.
- Existing scans stay green: `no_source_uses_detached_process`, `no_source_uses_new_console_or_raw_flag_values`, `command_new_is_only_used_by_the_fence_os_and_client`.

The fake engine is a small Rust bin in `forge-engines`. It understands `--child` and `--grandchild`, writes pid files, emits one minimal NDJSON line as the parent, and sleeps. It never uses a shell.

### Slice C

- `claude_fixture_parses_snapshot`.
- `codex_fixture_parses_snapshot`.
- `cursor_agent_fixture_parses_snapshot`.
- `opencode_fixture_parses_snapshot`.
- `fixtures_parse_to_same_canonical_sequence`.
- `malformed_json_is_recoverable_error_event_and_stream_continues` when the format can continue.
- `invalid_utf8_is_stream_error_event`.
- `missing_required_field_is_fatal_parse_error`.
- `tool_input_and_output_summaries_are_truncated`.
- `usage_is_cumulative_and_cost_is_exact`.
- `session_resume_token_is_captured`.
- `cli_backend_uses_registry_parser_and_runner` with the fake engine.
- `cli_backend_resume_passes_token_to_engine` with the fake engine.
- `live_smoke_claude`, `live_smoke_codex`, `live_smoke_cursor_agent`, `live_smoke_opencode`, all `#[ignore]` and all skipped individually when that CLI is absent. A smoke run uses a trivial prompt, requires `SessionStarted` if the engine emits one, requires assistant text, and ends in `TurnEnd::Completed`.
- `real_engine_tool_grandchild_has_no_visible_console`, `#[ignore]`. The selected engine runs the console probe as a subagent or shell command using the researched non-interactive permission flags. The probe writes `absent` or `hidden` to the output file. `visible` or a missing file fails the explicit run.

### Slice D

- `sse_events_split_across_network_chunks`.
- `sse_done_frame_ends_stream`.
- `anthropic_fixture_stream_parses_snapshot` against a local mock server.
- `openai_fixture_stream_parses_snapshot` against a local mock server.
- `ollama_ndjson_stream_parses_snapshot` against a local mock server.
- `api_and_ollama_backends_are_dyn_backend_objects`.
- `backend_construction_makes_no_network_call` measured by a mock server hit counter.
- `api_key_debug_and_error_do_not_leak_key`.
- `http_error_never_contains_authorization_header_or_key`.
- `anthropic_auth_error_maps_to_auth_kind`.
- `openai_rate_limit_maps_to_rate_limited_kind`.
- `ollama_non_loopback_endpoint_is_rejected` for DNS names and public IP literals.
- `ollama_localhost_and_loopback_ip_are_accepted`.
- `<engine>_plan_usage_fixture_parses` for each researched CLI that exposes usage.
- `unsupported_engine_has_no_plan_reader`.
- ignored live tests: `anthropic_live_smoke_requires_env_key`, `openai_live_smoke_requires_env_key`, `ollama_live_smoke_requires_local_server`.

## 9. Risks

- Engine stream formats change without notice. The versioned detection report plus fixture snapshots make format drift visible, but the fixture may represent an older CLI than the installed one.
- npm shim formats vary by npm version and package manager. The resolver must fail closed to the hidden `cmd` fallback rather than misparsing a path.
- `PROC_THREAD_ATTRIBUTE_JOB_LIST` can fail when Forge itself is inside a restrictive job. The runner must return a spawn error rather than silently running outside the job. If this happens in common IDE terminals, the fallback needs a controlled launcher process and a new decision.
- Manual `CreateProcessW` must reproduce command-line quoting, environment-block ordering, cwd and inheritable pipe handles exactly. This is the highest-risk code in M2 and belongs in the security review.
- macOS cannot offer the same kernel-backed tree cleanup as a Windows Job Object. Process-group kill is strong for cooperative trees but cannot catch a grandchild that creates its own session.
- Real-engine console and live smoke tests cost tokens and depend on account state. They are explicit ignored tests, not CI gates while CI remains manual-only.
- API streaming support in reqwest pulls a large dependency tree. cargo-deny must stay green before slice D merges.
- Claude Code, Codex or Cursor may expose plan usage only in interactive UI rather than machine-readable output. The reader returns `None` unless research proves a stable interface.
- Engine config redirection can conflict with existing sign-ins. See open question 1.

## 10. Open product questions for the user

1. **Engine sign-in config.** Should Forge redirect engine-specific config dirs into `.forge` even when that logs the engine out, or should M2 keep the existing sign-in location and treat it as a documented C:/home exception? Recommended: keep the existing sign-in location in M2, redirect only cache and temp variables, and use a redirected config dir only for an engine whose documented format keeps sign-in working.
2. **Process-tree lifetime.** Should Forge kill grandchildren that remain after the main engine exits normally? Recommended: yes in M2, because a turn owns its tree. Add explicit Forge-managed dev-server processes later for servers the user wants to keep.
3. **Default timeouts.** Are 10 minutes idle, 4 hours ceiling and 2 seconds kill grace acceptable defaults, with per-turn overrides? Recommended: yes.

## 11. Acceptance checklist

| ROADMAP or HANDOFF item | Done means |
|---|---|
| Detect `claude`, `codex`, `cursor-agent`, `opencode` and versions | detection report finds installed CLIs; fake-detection tests pass; no install happens |
| Registry builds argv/env per engine through `ProcessFence` | registry unit tests pass; source scan still restricts `Command::new`; every launch uses the fence |
| NDJSON stream parsers per engine | four parser fixtures produce snapshots; malformed input behavior tested |
| Fixtures parse into identical event sequences | `fixtures_parse_to_same_canonical_sequence` passes; snapshots have volatile ids redacted |
| Resume | token capture and argv construction tests pass; live smoke uses a resumed turn where research says the CLI supports it |
| Interrupt, no orphans | `interrupt_leaves_no_orphan_processes` passes on Windows; macOS twin compiles and runs when CI is manually invoked |
| Idle and ceiling timeouts | both timeout tests pass and emit exactly one terminal event |
| Usage and cost capture | CLI fixture tests and API mock tests prove cumulative usage; unknown cost stays absent |
| Plan-usage readers | every documented reader parses its fixture; unsupported engines return `None` |
| API-key backends behind the same trait | Anthropic and OpenAI backends run as `dyn EngineBackend` against local mocks |
| Ollama backend behind the same trait | Ollama backend runs as `dyn EngineBackend` against a local mock; non-loopback endpoints fail |
| Network only when configured | constructor no-hit test passes; ignored live tests require env config or local server |
| Live smoke | explicit ignored run records output in `docs/evidence/M2/live-smoke.txt` for every engine installed on the dev PC |
| Real engine grandchild console | explicit ignored run records probe output in `docs/evidence/M2/real-engine-console.txt`; no `visible` result accepted |
| Local checks | affected tests, `cargo fmt --check`, workspace clippy and cargo-deny pass before merge |
