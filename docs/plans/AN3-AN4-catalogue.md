# AN3 + AN4 — existing features into the catalogue, and sessions that manage themselves

Status: **implementation plan, 2026-12-05.** Parent plan: `docs/plans/agent-native.md` (§2, §3, §6; D156–D161). Built on `main` at `5cde861` (AN1 + AN2 merged, protocol 17). Nothing here is built.

## Goal

**AN3.** Every built area an agent can use is reachable through the one door (`forge_find` / `forge_read` / `forge_do` / `forge_wait`): projects, sessions and turns, engines and agents, Hydra heads (stream and diff), source control, terminals (including the user's), the code index, browser tabs, and "open this file at a line for the user". Every `Later*` id of the exposure map becomes a catalogue id or a named refusal. The remaining unnamed controls get agent IDs, popups become visible to snapshots, and the tool list does not grow.

**AN4.** A session keeps a ledger, reports its context, hands off, compacts (a fresh engine conversation at the next turn boundary, seeded from the ledger and the last turns), forks, and a project has a settings store with layers and classes.

## Acceptance (from `docs/plans/agent-native.md` §6)

- **AN3:** each area's main job driven through tools alone (tests). Plus the principle checks for every new entry: P1 (exposure decided), P4 (stale and undo tests for writes), P5 (error snapshots), P6 (tools/list unchanged), P3 (ratchet goes down).
- **AN4:** a hand-off test where the new session finishes without the old transcript; `settings.set` refuses a security key.

Evidence goes into ROADMAP M7.5 as test names (rule 7), written by docs-keeper after the last wave, not by slices.

---

## 1. Facts checked in the code

| Question | Answer | Where |
|---|---|---|
| The `Later*` ids | 29 ids in `later::ALL` (project.open, session.update/delete/send/interrupt/rewind, engines, engine.options, repo.blob/status/diff/branches/stage/unstage/discard/commit/branch.create/branch.switch, index.status/refresh, head.diff, terminal.open/close/input, terminals, terminal.output, terminal, browser.tabs, browser.tab.close). | `crates/forge-core/src/surface/exposure.rs:49-111` |
| How the catalogue is collected | One `LazyLock` chaining `projects::RESOURCES`, `sessions::{ACTIONS,RESOURCES,EVENTS}`. | `surface/catalogue.rs:60-67` |
| Tests that break when the catalogue grows | `find_matches_id_feature_and_help` asserts `find(None,None).len() == 4` and exact kinds for "session"; `exposure_names_only_catalogue_ids` asserts literal `LaterResource(...)` values; `later_entries_only_shrink` asserts `<= 29`. | `catalogue.rs:347-358`, `exposure.rs:309-541` |
| `forge_find()` with no word | Lists up to 40 lines then "N more; add a word". With ~50 entries this hides most of the catalogue. | `crates/forge-mcp/src/entry_tools.rs:11, 187-207` |
| What `bind` can see | `BindCtx { project }` only; no project root, no caller session, no target row. | `surface/spec.rs:34-37` |
| How the door authorizes | `authorize` checks class, Build mode and `input_project(input)` only. A `session`, `terminal`, `tab` or `head` id in the input is never checked against the caller's project. `Caller::Agent` drops the session id that `McpCaps::session` returns. | `crates/forge-daemon/src/surface_wire.rs:22-25, 87-159, 216-228` |
| What `forge_wait` delivers to agents | Events whose topic is not `session:<id>` are dropped for agents (`topic_session(..)?`), so project-topic events such as `term.exited` never arrive. | `surface_wire.rs:338-361`; `crates/forge-daemon/src/terminals.rs:485-512` |
| Repo writes during an agent turn | Every mutation (`Stage`, `Commit`, `CreateBranch`, `SwitchBranch`) returns `BusyProject` while **any** turn runs in the project, including the caller's own, so `repo.commit` from inside a turn would always fail. | `crates/forge-daemon/src/repo.rs:114-137`, `turns.rs:1249-1253` |
| Typed repo request sites | `RepoRequest::{Stage,Commit,CreateBranch,SwitchBranch}` are built in 37 places across 8 files; adding an actor field to them is expensive. | grep `RepoRequest::(Stage|Commit|CreateBranch|SwitchBranch) {` |
| Hunk ids | FNV-1a, 16 hex characters: short enough to show in full. | `crates/forge-git/src/diff.rs:164-171` |
| Terminal open trusts `cwd` | `TermSpec.cwd` is used as the project for the fence with no check against the project root; `TermInfo` has no owner. | `terminals.rs:169-187`, `crates/forge-core/src/ipc_term.rs:39-67`, `server.rs:1244-1256` |
| Terminal text | The daemon keeps raw PTY bytes (4 MiB ring); `forge-term` (alacritty) is only a dev-dependency of the daemon. | `terminals.rs:26-120`; `crates/forge-daemon/Cargo.toml:31-33` |
| Head diff | `HeadCall::Diff` is user-only in `authorize`; the user path with `lead: Some(x)` only sees heads whose lead is `x`. `HeadRow` carries the head's own `session`. | `crates/forge-core/src/hydra.rs:529-543, 676-705`; `server.rs:864-889`; `crates/forge-hydra/src/service.rs:1010-1011` |
| Transcript | There is no transcript request; the window folds `session:<id>` events (`turn.started`, `engine.text_final`, `engine.tool_call_*`, `turn.ended`). `TurnStarted.prompt` is the user's text without Forge prefixes. | `crates/forge-core/src/agent.rs:294-333`, `engine.rs:90-154`; `turns.rs:1065-1080` |
| Prompt prefixes | Mode prefix, rewind note, Hydra notices, lead prefix, then the primer outermost — only when MCP is attached. | `crates/forge-daemon/src/turns.rs:761-788, 931-962` |
| One-shot next-turn state | The rewind note is a `kv` key read at turn start and cleared after `begin_turn` — the pattern for a pending seed. | `turns.rs:765-769, 1046-1051, 1255-1264, 1488-1490` |
| Which conversation a turn resumes | `last_resume_token` = newest turn of this session/engine/agent with a token, no notion of a boundary. A compacted turn that fails before it gets a token would resume the old, long conversation. | `crates/forge-store/src/sqlite.rs:728-747`, `turns.rs:800-804` |
| Session settings | `SessionPatch.settings` replaces the whole `SessionSettings`; `bind` cannot merge without the current row. `StartTurn` needs engine, model, effort, mode and ACP selection. | `agent.rs:159-253`; `crates/forge-ui/src/agent/state.rs:930-955` |
| Store and its fakes | `Store` is a trait implemented by `SqliteStore` **and** by test fakes in `forge-daemon/tests/common/mod.rs` and `tests/turns.rs`; a new required method breaks both fakes. Migrations stop at `0004`. `kv` table exists. | `crates/forge-store/src/lib.rs:44-98`, `migrate.rs:17-36`, `migrations/0002_agentic.sql:25-28`; `forge-daemon/tests/common/mod.rs:61-180`, `tests/turns.rs:309-447` |
| Token usage | Claude's `result.usage` is the sum over all model calls of a turn, so `input_tokens` is not the context size; per-message `assistant.message.usage` exists. The window's ring uses input+output. `context_window` is known only for Claude models (200k). ACP `usage_update` carries `used`/`size` but Forge does not parse it. | `crates/forge-engines/src/parse_claude.rs:231-253`; `docs/plans/M2-engine-cli-notes.md:74, 103`; `crates/forge-ui/src/composer/mod.rs:486-493`; `crates/forge-engines/src/models.rs:29-39`; `crates/forge-engines/src/bin/forge-fake-acp.rs:243` |
| Snapshot and popups | `Walker.visit` returns right after pushing an interactive or label node, so a popup whose accessibility parent is the button that opened it is never listed. | `crates/forge-ui/src/drive/snapshot.rs:134-157` |
| Ratchet | Counts interactive, visible widgets from `prev_pass.widgets` without an author id or the view-only class; rewrites `agent_ratchet.json` when a count falls. Today: no project 9, Agentic 25, Agentic + browser 14, IDE 53. The 8 window resize edges are unnamed on every screen. | `crates/forge-ui/tests/agent_ratchet.rs:50-78, 292-337`, `agent_ratchet.json`; `crates/forge-ui/src/chrome.rs:150-156` |
| Destructive controls in the window | `session.menu.delete:<id>` already carries `.action("session.delete").protected()`. | `crates/forge-ui/src/sessions.rs:502-509` |
| Problems and Tests panels | Placeholders: "language-server diagnostics are not wired yet", "test running is not wired yet". | `crates/forge-ui/src/ide/bottom.rs:209-215` |
| Opening a file in the IDE | `IdeState::open_file` is private and has no line argument. | `crates/forge-ui/src/ide/mod.rs:224-250` |
| Dev command | Detected in the window (`detect_dev_command`); nothing stores a per-project value. | `crates/forge-ui/src/ide/dev.rs:32`, `ide/terminal_view.rs:285` |
| Index auto switch | App-wide, `kv` key `index.config`; `IndexCall::SetAuto` is `NotForAgents(Admin)`. | `crates/forge-daemon/src/index_wire.rs:171-215`; `exposure.rs:223` |
| Window driving | `ui_link` exists only with the `dev-ui-drive` feature, so the window has no always-on push channel besides the browser's. | `crates/forge-app/src/main.rs:16-17, 512-514` |
| Status slot | `StatusSlot::{PlanWaiting, Running, Hydra, Error}`; plan approval is the only "needs you" item today. | `crates/forge-ui/src/agent/state.rs:884-907` |
| Tool-list budget | `tools_list_fits_the_token_budget_for_every_turn_kind`, six turn kinds, 3,000 tokens. | `crates/forge-mcp/tests/budget.rs:41-93` |
| NOTICE | No repository-root `NOTICE` file; only `crates/forge-engines/data/NOTICE`. | glob |

### Engine compaction: can it be triggered from outside?

| Engine | Answer | Evidence | Status |
|---|---|---|---|
| Claude Code | **Yes, documented.** Sending `/compact [instructions]` as the prompt of a resumed print-mode run compacts the conversation and emits a `system` message with subtype `compact_boundary` (`compact_metadata.pre_tokens`, `trigger`). With nothing to summarise it succeeds with "Not enough messages to compact." and no boundary. `compact`, `context` and `autocompact` are listed in `system/init.slash_commands` of our own recorded print-mode fixture. | Agent SDK docs, "Commands in Agent SDK sessions" (code.claude.com/docs/en/agent-sdk/slash-commands); `crates/forge-engines/tests/fixtures/claude/ping.ndjson` line 1 (`claude_code_version` 2.1.280) | Verified from docs and fixture; **not run live**. The command must start the prompt, and Forge prefixes every MCP turn's prompt (primer, mode text, notices), so it would need a special prefix-free turn. |
| Codex | **No path through `codex exec`.** The non-interactive docs describe `exec` and `exec resume` with no slash commands. Secondary sources say compaction is a TUI command and an app-server JSON-RPC (`thread/compact/start`); Forge runs `codex exec` (D146), not the app-server. Codex also compacts by itself near its limit. | developers.openai.com/codex/noninteractive; secondary write-ups | **Not verified.** |
| ACP agents | **No protocol method.** The `session/update` variants we know are listed in `docs/research/acp.md:18`; an agent may advertise `/compact` through `available_commands_update` (OpenCode sends that update), but Forge ignores the update today and the behaviour differs per agent. | `docs/research/acp.md:12, 18`; `forge-fake-acp.rs:175` | **Not verified** per agent. |

`claude --help` and `codex --help` were **not** run in this pass (the architect had no shell); slice C1 may run them read-only to confirm `--fork-session` and print-mode `/compact` and records the output in its report.

**Consequence:** AN4 compacts the Forge way for every engine (fresh conversation, seeded from the ledger and the last turns). It is engine-independent, testable with a scripted model, and costs no hidden summarisation call. Using Claude's own `/compact` is owner question 6.

---

## 2. Decisions taken in this plan (to become D-rows; numbers assigned at merge)

- **D-a Feature modules own their exposure.** `exposure.rs` maps each `Request` variant to a constant defined in the feature's module (`repo::EXPOSE_STATUS`, …). A feature slice switches its constants from `Later*` to `Action`/`Resource` in its own file. `later::ALL` becomes `later_ids()`, the union of each module's `LATER` list. The catalogue chains every module's `ACTIONS` / `RESOURCES` / `EVENTS` (arrays that start empty). This lets parallel slices add entries without touching shared files.
- **D-b The door knows who and what.** `BindCtx` carries the project root, the calling session, and the prefetched target session (`input.session`, else the caller's own). After `bind`, the door checks the typed request's real target (`request_target`) against the grant: session → project, terminal → project and opener, tab → owner, head → lead. Agents may type into or close only terminals they opened, and close only their own browser tab; they may not delete, interrupt, rewind or send to their own session.
- **D-c The actor travels with the request.** The door runs the typed request inside a task-local `Actor` (the calling session). Repo mutations ignore the caller's own running turn when they check "an agent is writing"; settings use it to refuse security keys. The actor is never taken from request JSON.
- **D-d What is left out (P8).** `repo.blob` (agents read files and `git show`; new `NotForAgents::FileTools`), the Problems and Tests panels (no data yet), device and history of the **user's** tabs (agents have `browser_set_device` / `browser_back` for their own), `Heads::Open` (unchanged). `terminal.run` exists because the user sees the terminal and it outlives the turn; its help says to use your own shell for quick commands.
- **D-e Terminal text is ours.** A small ANSI and carriage-return stripper in `forge-core` turns ring bytes into plain lines; `terminal.output` takes `lines` and `grep`.
- **D-f `editor.open` is a hub event.** The daemon publishes `editor.open` on the project topic; the window opens the file at the line when the event arrives live (not from a replay older than 30 s). No new push channel.
- **D-g Discovery stays flat.** No new native tools in AN3 or AN4. `forge_find()` without a word lists features with counts. A test pins the tool names per turn kind.
- **D-h Protocol 18.** `Request::Session { call: SessionCall }`, `Request::Settings { call: SettingsCall }`, `Request::Editor { call: EditorCall }` and their replies; `TermSpec.opened_by` and `TermInfo.opened_by` (serde default `None`).
- **D-i Store v5.** Tables `session_ledgers`, `session_links`, `session_seeds`, `settings`; columns `sessions.context_epoch`, `turns.context_tokens`. New `Store` methods have default bodies so test fakes keep compiling. All settings live in the database, none in `.forge/`, because agents can edit any file in the project.
- **D-j Ledger.** One row per session with a revision; fields goal, phase (+ reason, required when the phase changes), next, decisions, open questions, files in play, tried; every field bounded and re-clamped on read. Follows KiroCrew's session-ledger behaviour (credited in `NOTICE`), written from scratch.
- **D-k Compaction is Forge's.** `session.compact` stores a pending seed with `fresh = true`; the next turn starts without a resume token, prefixes the seed (not stored in the transcript), and sets `context_epoch` to its turn number; `last_resume_token` ignores turns before the epoch. Optional `then` text starts that next turn by itself when the current one ends.
- **D-l Hand-off and fork.** `session.handoff` creates (or picks) a session, copies the ledger, writes a pending seed, starts a turn whose visible prompt is `[hand-off from session #42] <brief>`, links the two sessions and puts a notice line in both chats. It is refused while the source has open heads. `session.fork` does the same without marking the source and without starting a turn unless a brief is given; merge-back stays with Hydra.
- **D-m Context is measured per model call.** New `EngineEvent::ContextUsed { tokens, window }` from Claude's per-message usage and ACP `usage_update`; the daemon keeps the turn's last value in `turns.context_tokens`. Codex reports none (unknown, shown as unknown).
- **D-n Settings registry.** A const table of keys with kind, class (`ordinary` → write, `security` → admin), default, layers and whether it is live. Agents may set only ordinary keys on their own project's layer; the app layer is people-only. `workspace.grant` (`none | read | write`, security, per project) becomes live in `authorize`; per-role grants come with the M8 screens.
- **D-o Self-service.** `session.ledger.patch` and `session.compact` on the caller's own session are allowed in every mode; other writes still need Build.
- **D-p Cross-session limits.** At most 8 `session.send` + `session.handoff` + `session.fork` per turn; sends to a running session answer `Busy`; sends to a Hydra head's session are refused (use `subagent_send`); the visible prompt starts `[from session #42]`.
- **D-q Destructive controls are protected.** Any window control whose action is `destructive`, `external` or `admin` is `.protected()`, so `forge_ui_click` can never bypass an approval. A test enforces it.

---

## 3. Public types and signatures

### 3.1 `forge-core::surface` (N0 unless noted)

```rust
// surface/spec.rs
#[derive(Debug, Clone)]
pub struct TargetSession { pub row: SessionRow, pub running_turn: Option<TurnId>, pub is_head: bool }

#[derive(Debug, Clone)]
pub struct BindCtx {
    pub project: ProjectId,
    pub root: PathBuf,                    // the project's folder; empty for app-scope user calls
    pub caller: Option<SessionId>,        // the calling agent's own session; None for people
    pub session: Option<TargetSession>,   // input `session`, else the caller's own
}

#[derive(Debug, Clone, Copy)]
pub struct RenderCtx { pub now_ms: UnixMs, pub rev: u64, pub only_project: Option<ProjectId>, pub caller: Option<SessionId> }

pub struct ActionSpec {
    /* existing fields … */
    pub self_service: bool,               // own session: allowed in every mode (D-o)
    pub person: Option<&'static str>,     // where a person does this, for needs_approval text
}
```

```rust
// surface/target.rs (new)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    None,
    Project(ProjectId),
    NewProject,
    Session(SessionId),
    Terminal(TermId),
    Head { lead: Option<SessionId>, head: HeadId },
    Tab(TabId),
}
#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]
pub fn request_target(req: &Request) -> Target;   // exhaustive, like `exposure`
```

```rust
// surface/exposure.rs
pub enum NotForAgents { /* existing … */ FileTools }     // "agents read files and git objects with their own tools (P8)"
pub fn later_ids() -> Vec<&'static str>;                  // chains every module's LATER
// arms reference module constants, e.g.
//   Request::DeleteSession { .. } => sessions::EXPOSE_DELETE,
//   TermRequest::Open { spec } if spec.command.is_some() … → written as a match on spec.command inside term_exposure
```

Feature modules (all created by N0 with ids, `FEATURE`, `EXPOSE_*` constants set to `Later*`, `LATER` lists, and empty `pub static ACTIONS: [ActionSpec; 0]`, `RESOURCES`, `EVENTS`):

| File | Feature | Filled by |
|---|---|---|
| `surface/projects.rs` | projects | A-sessions (project.open) |
| `surface/sessions.rs` | sessions | A-sessions |
| `surface/engines.rs` | engines | A-sessions |
| `surface/heads.rs` | heads | A-misc |
| `surface/repo.rs` | repo | A-repo |
| `surface/terminal.rs`, `surface/ansi.rs` | terminal | A-terminal |
| `surface/index.rs` | index | A-misc |
| `surface/browser.rs` | browser | A-misc |
| `surface/editor.rs` | editor | A-editor |
| `surface/ledger.rs` | sessions (ledger, context) | B-ledger |
| `surface/handoff.rs` | sessions (handoff, fork) | H1 |
| `surface/compact.rs` | sessions (compact) | C1 |
| `surface/settings.rs` | settings | B-settings |

```rust
// surface/catalogue.rs
pub struct FeatureCount { pub feature: &'static str, pub count: usize, pub first: Vec<&'static str> }
impl Catalogue { pub fn features(&self) -> Vec<FeatureCount>; }   // for forge_find() with no word
```

### 3.2 Wire, protocol 18 (N0)

```rust
// crates/forge-core/src/ipc.rs
Request::Session  { call: SessionCall }
Request::Settings { call: SettingsCall }
Request::Editor   { call: EditorCall }
Reply::Session    { reply: SessionReply }
Reply::Settings   { reply: SettingsReply }
Reply::Editor     { reply: EditorReply }
pub const PROTOCOL_VERSION: u32 = 18;
```

```rust
// crates/forge-core/src/ipc_session.rs (new)
pub enum SessionCall {
    Transcript { session: SessionId, before: Option<u32>, turns: u8, full_turn: Option<u32> },
    Context { session: SessionId },
    Ledger { session: SessionId },
    PatchLedger { session: SessionId, rev: Option<u64>, patch: LedgerPatch },
    Handoff(HandoffSpec),
    Compact { session: SessionId, keep_turns: u8, then: Option<String> },
    Fork { session: SessionId, title: Option<String>, brief: Option<String> },
}
pub struct HandoffSpec {
    pub from: SessionId, pub to: Option<SessionId>, pub brief: Option<String>,
    pub engine: Option<EngineKind>, pub agent: Option<AgentId>, pub model: Option<ModelId>,
    pub mode: Option<AgentMode>, pub title: Option<String>,
}
pub struct ToolTally { pub name: String, pub calls: u32, pub failed: u32 }
pub struct TranscriptTurn {
    pub n: u32, pub mode: AgentMode, pub engine: String, pub prompt: String, pub answer: String,
    pub tools: Vec<ToolTally>, pub outcome: Option<TurnEnd>,
    pub input_tokens: Option<u64>, pub output_tokens: Option<u64>, pub started_ms: UnixMs,
}
pub enum LinkKind { Handoff, Fork }
pub struct SessionLink { pub from: SessionId, pub to: SessionId, pub kind: LinkKind, pub at_ms: UnixMs }
pub struct TranscriptPage { pub session: SessionId, pub title: String, pub total_turns: u32, pub links: Vec<SessionLink>, pub turns: Vec<TranscriptTurn> }
pub struct ContextTurn { pub n: u32, pub context: Option<u64>, pub input: Option<u64>, pub output: Option<u64> }
pub struct ContextView {
    pub session: SessionId, pub engine: String, pub window: Option<u64>, pub used: Option<u64>,
    pub epoch: u32, pub turns: Vec<ContextTurn>, pub ledger_rev: Option<u64>, pub compact_at_pct: u8,
    pub compact_pending: bool,
}
pub enum SessionError { NotFound, Busy(String), Stale { current: u64 }, Refused(String), BadInput(String) }
pub enum SessionReply {
    Transcript(TranscriptPage),
    Context(ContextView),
    Ledger(Option<LedgerView>),
    LedgerPatched { view: LedgerView, dropped: u32 },
    HandedOff { to: SessionId, created: bool, turn: Option<TurnId> },
    CompactQueued { session: SessionId, followup: bool },
    Forked { to: SessionId, turn: Option<TurnId> },
    Refused(SessionError),
}
```

```rust
// crates/forge-core/src/ledger.rs (N0: types; L0: logic)
pub struct Ledger { pub goal: String, pub phase: String, pub phase_reason: Option<String>, pub next: String,
                    pub decisions: Vec<String>, pub questions: Vec<String>, pub files: Vec<String>, pub tried: Vec<String> }
pub struct LedgerView { pub session: SessionId, pub rev: u64, pub updated_ms: UnixMs, pub ledger: Ledger }
pub struct LedgerPatch {
    pub goal: Option<String>, pub phase: Option<String>, pub reason: Option<String>, pub next: Option<String>,
    pub add_decisions: Vec<String>, pub add_questions: Vec<String>, pub resolve_questions: Vec<u32>,
    pub files: Option<Vec<String>>, pub add_tried: Vec<String>,
}
pub struct LedgerLimits;  // GOAL 300, PHASE 40, REASON 200, NEXT 300, ITEM 200, DECISIONS 30, QUESTIONS 20, FILES 30, TRIED 20 (oldest dropped)
// L0:
impl Ledger {
    pub fn apply(&mut self, patch: &LedgerPatch) -> Result<u32 /*dropped*/, LedgerError>;   // phase change without reason → error
    pub fn clamp(&mut self);
}
pub enum LedgerError { PhaseNeedsReason, QuestionNotFound(u32), TooLong { field: &'static str, max: usize } }
pub enum SeedKind { Handoff { from: SessionId, title: String }, Fork { from: SessionId }, Compact { epoch_turn: u32 } }
pub fn seed_text(kind: &SeedKind, ledger: Option<&LedgerView>, last_turns: &[TranscriptTurn], brief: Option<&str>) -> String; // ≤ 6,000 bytes
pub fn ledger_line(view: &LedgerView) -> String;                                  // ≤ 160 bytes, for the primer
pub fn render_ledger(view: &LedgerView, now_ms: UnixMs) -> String;               // resource text
```

```rust
// crates/forge-core/src/ipc_settings.rs (new, N0)
pub enum SettingsLayer { App, Project }
pub enum SettingSource { Default, App, Project }
pub struct SettingValue { pub key: String, pub value: serde_json::Value, pub source: SettingSource, pub security: bool, pub live: bool, pub rev: u64 }
pub struct SettingsView { pub project: ProjectId, pub rev: u64, pub rows: Vec<SettingValue> }
pub struct SettingSet { pub project: ProjectId, pub layer: SettingsLayer, pub key: String,
                        pub value: Option<serde_json::Value> /* None = clear */, pub rev: Option<u64> }
pub enum SettingsError { UnknownKey { key: String, known: Vec<String> }, WrongKind { key: String, expected: String },
                         PeopleOnly { key: String, why: String }, Stale { current: u64 }, LayerNotAllowed { key: String } }
pub enum SettingsCall { Read { project: ProjectId }, Set(SettingSet) }
pub enum SettingsReply { View(SettingsView), Set { key: String, old: Option<serde_json::Value>, new: Option<serde_json::Value>, rev: u64 }, Refused(SettingsError) }
```

```rust
// crates/forge-core/src/settings.rs (N0: types; B-settings: the table and resolve)
pub enum SettingClass { Ordinary, Security }
pub enum SettingKind { Text { max_len: u32 }, Number { min: i64, max: i64 }, Flag, List { max_items: u32, max_len: u32 }, Choice(&'static [&'static str]) }
pub enum SettingDefault { Unset, Text(&'static str), Number(i64), Flag(bool), Choice(&'static str), EmptyList }
pub struct SettingSpec { pub key: &'static str, pub help: &'static str, pub kind: SettingKind, pub class: SettingClass,
                         pub default: SettingDefault, pub app_layer: bool, pub project_layer: bool, pub live: bool }
pub static SETTINGS: [SettingSpec; N];
pub fn setting(key: &str) -> Option<&'static SettingSpec>;
pub fn check_value(spec: &SettingSpec, value: &serde_json::Value) -> Result<(), String>;
pub fn resolve(spec: &SettingSpec, app: Option<&serde_json::Value>, project: Option<&serde_json::Value>) -> (serde_json::Value, SettingSource);
```

```rust
// crates/forge-core/src/ipc_editor.rs (new, N0)
pub enum EditorCall { Open { project: ProjectId, path: String /* project-relative, '/' separators */, line: Option<u32> } }
pub enum EditorReply { Asked { event: EventSeq } }
```

```rust
// crates/forge-core/src/ipc_term.rs (N0)
pub struct TermSpec { /* … */ #[serde(default, skip_serializing_if = "Option::is_none")] pub opened_by: Option<SessionId> }
pub struct TermInfo { /* … */ #[serde(default, skip_serializing_if = "Option::is_none")] pub opened_by: Option<SessionId> }
```

```rust
// crates/forge-core/src/engine.rs (S3)
EngineEvent::ContextUsed { tokens: u64, window: Option<u64> }    // store_kind "engine.context_used"
```

### 3.3 `forge-store` (S2)

```rust
// crates/forge-store/src/lib.rs — new trait methods, each with a default body
// (reads: Ok(None)/Ok(empty)/Ok(0); writes: Err(StoreError::InvalidData("not supported by this store")))
fn ledger(&self, session: SessionId) -> Result<Option<(u64 /*rev*/, String /*doc_json*/, UnixMs)>, StoreError>;
fn put_ledger(&self, session: SessionId, expected_rev: Option<u64>, doc_json: &str, at_ms: UnixMs)
    -> Result<Result<u64 /*new rev*/, u64 /*current rev*/>, StoreError>;
fn add_session_link(&self, from: SessionId, to: SessionId, kind: &str, at_ms: UnixMs) -> Result<(), StoreError>;
fn session_links(&self, session: SessionId) -> Result<Vec<(SessionId, SessionId, String, UnixMs)>, StoreError>; // either side
fn set_seed(&self, session: SessionId, seed: &str, fresh: bool, then_prompt: Option<&str>, at_ms: UnixMs) -> Result<(), StoreError>;
fn peek_seed(&self, session: SessionId) -> Result<Option<(String, bool, Option<String>)>, StoreError>;
fn take_seed(&self, session: SessionId) -> Result<Option<(String, bool, Option<String>)>, StoreError>; // delete and return
fn context_epoch(&self, session: SessionId) -> Result<u32, StoreError>;
fn set_context_epoch(&self, session: SessionId, n: u32) -> Result<(), StoreError>;
fn set_turn_context(&self, turn: TurnId, tokens: u64) -> Result<(), StoreError>;
fn turn_contexts(&self, session: SessionId) -> Result<Vec<(u32, Option<u64>)>, StoreError>;
fn settings_rows(&self, project: ProjectId) -> Result<Vec<(i64 /*0 = app*/, String, String /*json*/, u64)>, StoreError>;
fn put_setting(&self, layer_project: i64, key: &str, value_json: Option<&str>, expected_rev: Option<u64>, by: &str, at_ms: UnixMs)
    -> Result<Result<(Option<String> /*old*/, u64 /*rev*/), u64 /*current*/>, StoreError>;
fn head_by_session(&self, session: SessionId) -> Result<Option<HeadRecord>, StoreError>;
```

`last_resume_token` keeps its signature; its SQL adds `AND n >= (SELECT context_epoch FROM sessions WHERE id = ?1)`.

Migration `crates/forge-store/migrations/0005_sessions_settings.sql`:

```sql
ALTER TABLE sessions ADD COLUMN context_epoch INTEGER NOT NULL DEFAULT 0;
ALTER TABLE turns ADD COLUMN context_tokens INTEGER;

CREATE TABLE session_ledgers (
    session_id INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    rev INTEGER NOT NULL,
    doc_json TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);

CREATE TABLE session_links (
    id INTEGER PRIMARY KEY,
    from_session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    to_session INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);
CREATE INDEX session_links_from ON session_links(from_session);
CREATE INDEX session_links_to ON session_links(to_session);

CREATE TABLE session_seeds (
    session_id INTEGER PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    seed TEXT NOT NULL,
    fresh INTEGER NOT NULL,
    then_prompt TEXT,
    created_ms INTEGER NOT NULL
);

CREATE TABLE settings (
    project_id INTEGER NOT NULL,
    key TEXT NOT NULL,
    value_json TEXT NOT NULL,
    rev INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    updated_by TEXT NOT NULL,
    PRIMARY KEY (project_id, key)
);
```

`settings.project_id = 0` is the app layer (a NULL in a composite SQLite primary key would not be unique). `rev` is one counter across the table, kept in the single-row table `settings_counter` so it only goes up (a clear consumes a rev too; `MAX(rev) + 1` would reuse numbers after a clear). A project's view revision is that counter (`Store::settings_rev()`). `updated_by` is `user` or `session:<id>`.

### 3.4 Daemon (signatures)

```rust
// crates/forge-daemon/src/surface_wire.rs (F0b)
pub(crate) enum Caller { User, Agent { session: SessionId, project: ProjectId, scope: McpScope, grant: WorkspaceGrant } }
pub(crate) enum WorkspaceGrant { None, Read, Write }       // B-settings fills it from `workspace.grant`; F0b uses None
tokio::task_local! { static ACTOR: Option<SessionId>; }
pub(crate) fn current_actor() -> Option<SessionId>;          // None outside the door or for people
async fn prefetch_session(shared: &Shared, caller: &Caller, input: &Value, scope: Scope) -> Result<Option<TargetSession>, SurfaceError>;
async fn check_target(shared: &Shared, caller: &Caller, class: Class, grant: &Grant, req: &Request) -> Result<(), SurfaceError>;

// crates/forge-daemon/src/turns.rs (F0b)
pub async fn project_busy_except(&self, project: ProjectId, own: Option<SessionId>) -> bool;

// crates/forge-daemon/src/hydra_wire.rs (F0b)
impl McpCaps { pub fn bump_cross_session(&self, cap: &McpCap) -> u32; }   // per-turn counter, D-p

// stub files created by N0, filled later (each returns Result<Reply, IpcError>)
transcript_wire.rs::transcript(shared, session, before, turns, full_turn)   // A-sessions
ledger_wire.rs::{ledger, patch_ledger, context}                            // B-ledger
handoff_wire.rs::{handoff, fork}                                           // H1
compact_wire.rs::compact                                                   // C1
settings_wire.rs::{read, set}                                              // B-settings
editor_wire.rs::open                                                       // A-editor
```

---

## 4. The catalogue after AN3 and AN4

Conventions: every project- or session-scoped input accepts an optional `project` or `session`; agents default to their own. `[w]` write, `[d]` destructive, `[r]` read. "Self" = the agent's own session. All texts cap at 3,200 bytes (≈ 800 tokens) with a `… more:` line, like `sessions`.

### 4.1 Exposure map changes

| Variant | AN2 | After |
|---|---|---|
| `OpenProject` | LaterAction | Action `project.open` |
| `UpdateSession` / `DeleteSession` / `StartTurn` / `InterruptTurn` / `Rewind` | LaterAction | Action `session.update` / `session.delete` / `session.send` / `session.interrupt` / `session.rewind` |
| `Engines` / `ReadAgentOptions` | LaterResource | Resource `engines` / `engine.options` |
| `Repo::Blob` | LaterResource | NotForAgents(FileTools) |
| `Repo::Status/Diff/Branches` | LaterResource | Resource `repo.status` / `repo.diff` / `repo.branches` |
| `Repo::Stage` (stage / unstage / discard ops) | LaterAction | Action `repo.stage` / `repo.unstage` / `repo.discard` |
| `Repo::Commit/CreateBranch/SwitchBranch` | LaterAction | Action `repo.commit` / `repo.branch.create` / `repo.branch.switch` |
| `Index::Status` / `Index::Refresh` | Later | Resource `index.status` / Action `index.refresh` |
| `Heads::Diff` | LaterResource | Resource `head.diff` |
| `Term::Open` (`command` set / unset) | LaterAction | Action `terminal.run` / `terminal.open` |
| `Term::Close/Input` | LaterAction | Action `terminal.close` / `terminal.input` |
| `Term::List/State/Snapshot` | LaterResource | Resource `terminals` / `terminal` / `terminal.output` |
| `Browser::View` / `Browser::Admin::CloseTab` | Later | Resource `browser.tabs` / Action `browser.tab.close` |
| new `Session{Transcript/Context/Ledger}` | — | Resource `session.transcript` / `session.context` / `session.ledger` |
| new `Session{PatchLedger/Handoff/Compact/Fork}` | — | Action `session.ledger.patch` / `session.handoff` / `session.compact` / `session.fork` |
| new `Settings{Read/Set}` | — | Resource `settings` / Action `settings.set` |
| new `Editor{Open}` | — | Action `editor.open` |

`later_ids()` is empty after wave 4. §3's `session.read` is the resource `session.transcript` (resources are nouns, like `sessions`).

### 4.2 Entries

| Id | Kind · class · scope | Input (D152 subset) | Output · undo | Help (≤ 80 chars) |
|---|---|---|---|---|
| `project.open` | do · w · app | `root: str≤1024` | project id · none | open or add a project folder (others need the workspace grant) |
| `session.transcript` | read · project | `session?: int, before?: int, turns?: 1..20, full_turn?: int` | rows | a session's turns in short form: your prompt, tools, answer |
| `session.update` | do · w · session | `session?: int, title: str≤120` | session · none | rename a session |
| `session.send` | do · w · session | `session: int, text: str≤16000, mode?: build\|plan\|ask` | turn id · none | send a message to another session in this project; starts its turn |
| `session.interrupt` | do · w · session | `session: int` | stopped · none | stop another session's running turn |
| `session.rewind` | do · d · session | `session: int, checkpoint: 0..100000` | rewound · checkpoint | restore project files to a session checkpoint |
| `session.delete` | do · d · session | `session: int` | deleted · none | delete a session, its turns and its browser profile |
| `engines` | read · app | — | rows | engines and ACP agents on this PC: installed, version, models |
| `engine.options` | read · app | `agent: str≤64, project?: int` | rows | an ACP agent's options: model, mode, effort |
| `head.diff` | read · project | `head: int, lead?: int` | patch | a Hydra head's diff against its base (your own heads) |
| `repo.status` | read · project | `project?: int` | rows | git status of this project, one line per path |
| `repo.diff` | read · project | `path: str≤1024, staged?: bool, project?: int` | hunks | one file's diff by hunk, with the ids repo.stage takes |
| `repo.branches` | read · project | `project?: int` | rows | local branches and the current one |
| `repo.stage` | do · w · project | `path: str≤1024, hunk?: str≤16` | changed · token | stage a file or one hunk |
| `repo.unstage` | do · w · project | `path, hunk?` | changed · token | unstage a file or one hunk |
| `repo.discard` | do · d · project | `path, hunk?` | changed · token (safety ref) | throw away unstaged changes to a file or hunk |
| `repo.commit` | do · w · project | `message: str≤4000` | commit id · none | commit what is staged |
| `repo.branch.create` | do · w · project | `name: str≤200` | created · none | create a branch at HEAD |
| `repo.branch.switch` | do · w · project | `name: str≤200` | switched · none | switch branch (refused with uncommitted changes) |
| `terminals` | read · project | `project?: int` | rows | Forge terminals here: id, kind, command, running or exit, opener |
| `terminal` | read · project | `terminal: int` | row | one terminal's state and exit code |
| `terminal.output` | read · project | `terminal: int, lines?: 1..400, grep?: str≤80` | lines | a terminal's last lines as plain text, optionally filtered |
| `terminal.run` | do · w · project | `command: str≤2000, cwd?: str≤1024` | terminal id · none | run a command in a Forge terminal the user sees; outlives your turn |
| `terminal.open` | do · w · project | `cwd?: str≤1024` | terminal id · none | open an interactive shell in a Forge terminal |
| `terminal.input` | do · w · project | `terminal: int, text: str≤4096, enter?: bool` | written · none | type into a terminal you opened |
| `terminal.close` | do · w · project | `terminal: int` | closed · none | close a terminal you opened and stop its processes |
| `index.status` | read · project | `project?: int` | row | code index state for this project |
| `index.refresh` | do · w · project | `full?: bool` | started · none | sync the code index now |
| `browser.tabs` | read · project | `project?: int` | rows | browser tabs here: yours, other sessions', the user's |
| `browser.tab.close` | do · w · project | `tab: int` | closed · none | close your own browser tab |
| `editor.open` | do · w · project | `path: str≤1024, line?: 1..10000000` | asked · none | show a file at a line in the user's editor |
| `session.context` | read · session | `session?: int` | row | context used, window, per-turn sizes, ledger and compaction state |
| `session.ledger` | read · session | `session?: int` | row | a session's ledger: goal, phase, next, decisions, questions, files |
| `session.ledger.patch` | do · w · session · self-service | `session?, rev?: int, goal?: str≤300, phase?: str≤40, reason?: str≤200, next?: str≤300, add_decisions?: [str≤200]≤5, add_questions?: [str≤200]≤5, resolve_questions?: [int]≤5, files?: [str≤200]≤30, add_tried?: [str≤200]≤5` | rev · none | update your ledger in a few words; phase changes need a reason |
| `session.handoff` | do · w · session | `to?: int, brief?: str≤4000, engine?: claude\|codex\|acp, agent?: str≤64, model?: str≤128, mode?: build\|plan\|ask, title?: str≤120` | session id · none | hand this task to a new or named session with your ledger |
| `session.compact` | do · w · session · self-service | `session?: int, keep_turns?: 0..5, then?: str≤4000` | queued · none | restart the engine conversation at the next turn from your ledger |
| `session.fork` | do · w · session | `session?: int, title?: str≤120, brief?: str≤4000` | session id · none | start a sibling session with a copy of the ledger |
| `settings` | read · project | `project?: int` | rows | this project's settings with where each value comes from |
| `settings.set` | do · w · project | `key: enum(keys), text?: str≤2000, number?: int, flag?: bool, list?: [str≤512]≤20, clear?: bool, layer?: project\|app, rev?: int, project?: int` | rev · token | set or clear one setting; security settings are people-only |

Events (EventSpec; `forge_wait` topics; payloads ids and counts only):

| Topic | Hub kind (topic) | Line |
|---|---|---|
| `session.turn.ended` | `turn.ended` (session) | exists |
| `terminal.exited` | `term.exited` (project) | `terminal #7 exited · code 101` |
| `index.phase` | `index.phase` (project) | `index · project 3 · ready` |
| `session.ledger.changed` | `ledger.changed` (session) | `session #42 ledger rev 8` |
| `session.handed_off` | `session.handed_off` (session) | `session #42 handed off to #43` |
| `session.compacted` | `session.compacted` (session) | `session #42 started a fresh conversation at turn 9` |
| `settings.changed` | `settings.changed` (project) | `settings: dev.command changed in project 3 (rev 13)` |

Errors each area can return are the existing codes; each area's slice snapshots every one (P5).

### 4.3 Who may call what (agents)

| Rule | Where |
|---|---|
| Class table of AN1 unchanged (read own project; write needs Build; destructive/external → `needs_approval`; admin → `not_allowed`) | `authorize` |
| `self_service` actions on the caller's own session pass in every mode | F0b |
| Target project from the typed request must equal the grant; other project → `needs_grant` unless `workspace.grant` is `read` (reads) or `write` (writes) | F0b, B-settings |
| Terminal input/close: `TermInfo.opened_by == caller`; else `not_allowed` "terminal #3 is the user's; you may read it, not type into it or close it" | F0b |
| Tab close: `TabOwner::Agent { session } == caller` | F0b |
| `session.send/interrupt/rewind/delete` on the caller's own session → `not_allowed` with the alternative ("end your turn", "use session.compact") | bind |
| Sends to a head's session → `not_allowed` "use subagent_send" | bind (`TargetSession.is_head`) |
| More than 8 cross-session calls in one turn → `not_allowed` "8 cross-session calls per turn" | F0b |
| `project.open` → `NewProject` target → needs `workspace.grant = write` | F0b |
| `settings.set` on a security key or the app layer → `not_allowed` | settings_wire via `current_actor()` |

### 4.4 Text formats (examples; insta snapshots pin them)

`forge_find()`:
```
47 entries in 11 features; add a word, or forge_find(feature="repo")
browser (2): browser.tabs, browser.tab.close
editor (1): editor.open
engines (2): engines, engine.options
heads (1): head.diff
index (3): index.status, index.refresh, index.phase
projects (2): projects, project.open
repo (9): repo.status, repo.diff, repo.branches, repo.stage, …
sessions (19): sessions, session.transcript, session.context, session.ledger, …
settings (3): settings, settings.set, settings.changed
terminal (8): terminals, terminal, terminal.output, terminal.run, …
```
A destructive line ends `[destructive · ask the user]` until approvals exist; a self-service write in Plan shows `[write]`.

`forge_read("session.transcript", {"session": 41, "turns": 2})`:
```
session #41 "Browser tabs" · 7 turns · showing 6–7 · handed off to #43 · rev 9900
turn 6 · build · claude opus · completed · 12.3k in / 1.1k out
  you: make the tab strip close button work in every state
  tools: Read ×4, Edit ×2, Bash ×3 (1 failed)
  answer: Fixed: closing a tab now goes through CloseView and … (cut; full_turn=6)
turn 7 · build · claude opus · interrupted
  you: [from session #42] stop and summarise
  answer: (none)
… more: forge_read("session.transcript", {"session": 41, "before": 6})
```
Prompts cut at 300 characters, answers at 600 (3,000 with `full_turn`).

`forge_do("session.send", {"session": 43, "text": "run the tests"})`:
```
sent to session #43 · turn 2 started (build, claude opus)
watch: forge_wait(["session.turn.ended"], 55, session=43)
```

`forge_read("engines")`:
```
engines · rev 9900
claude 2.1.280 · installed · models opus, sonnet, haiku · effort low…max
codex 0.165.0 · installed · models gpt-5.5 (default), gpt-5.4 · effort low…xhigh
acp opencode "OpenCode" · installed · not signed in (opencode-login)
acp devin "Devin" · not installed
```

`forge_read("head.diff", {"head": 5})`:
```
head #5 ui-builder (session #61) · 3 files · +120 −14
M crates/forge-ui/src/sessions.rs +80 −10
… patch (cut at 2,400 bytes; truncated by Hydra: no)
```

`forge_read("repo.status")`:
```
repo.status · project 3 · main ↑2 · head 5cde861 · rev 9900
M. crates/forge-core/src/surface/repo.rs
.M crates/forge-daemon/src/repo.rs
?? notes.txt
```
Two-letter codes are index then worktree (`M`, `A`, `D`, `R`, `C`, `U`, `?`, `.` for unmodified), the same letters as git porcelain.

`forge_read("repo.diff", {"path": "src/lib.rs"})`:
```
repo.diff · src/lib.rs · unstaged · 2 hunks · rev 9900
hunk 3f2a9c0d41e7b2a8 @@ -10,6 +10,8 @@ fn main
 let a = 1;
+let b = 2;
hunk 0c9d1e2f3a4b5c6d @@ -40,3 +42,4 @@
-old
+new
stage one: forge_do("repo.stage", {"path": "src/lib.rs", "hunk": "3f2a9c0d41e7b2a8"})
```

`forge_do("repo.stage", …)`: `staged hunk 3f2a9c0d of src/lib.rs` · `undo: forge_do("repo.unstage", {"path": "src/lib.rs", "hunk": "<staged-side hash>"})` (the staged-side hash differs; the render says "read repo.diff with staged=true for the hunk id" when the reply cannot give it).

`forge_do("repo.commit", {"message": "…"})`: `committed 1a2b3c4 (2 staged files)`.

Stale: `error stale · the diff changed; read repo.diff again` with `next: forge_read("repo.diff", {"path": "src/lib.rs"})`.

`forge_read("terminals")`:
```
terminals · project 3 · rev 9900
#7 task "cargo test -p forge-ui" · exited 101 · opened by you
#3 shell pwsh · running · the user's
#9 dev "npm run dev" · running · opened by session #41
```

`forge_read("terminal.output", {"terminal": 7, "lines": 3, "grep": "error"})`:
```
terminal #7 · 1,204 lines · 3 matching "error", last 3
error[E0308]: mismatched types
error: could not compile `forge-ui` (lib test) due to 1 previous error
error: test failed, to rerun pass `-p forge-ui --lib`
```

`forge_do("terminal.run", {"command": "cargo test -p forge-ui"})`:
```
terminal #7 running "cargo test -p forge-ui" in the project folder
when it ends: forge_wait(["terminal.exited"], 55) then forge_read("terminal.output", {"terminal": 7, "grep": "error"})
```

`forge_read("browser.tabs")`:
```
browser.tabs · project 3 · rev 9900
tab 4 · yours · agent control · https://localhost:5173/settings
tab 2 · the user's · https://docs.rs/egui
tab 6 · session #41 · stopped
```

`forge_do("editor.open", {"path": "crates/forge-ui/src/sessions.rs", "line": 507})`: `asked the Forge window to show crates/forge-ui/src/sessions.rs:507 (it opens when the window shows project 3)`.

`forge_read("session.context")`:
```
context · session #42 · claude opus · window 200k
last turn #9: 141k in context (70%) · 3.2k out
since compaction at turn 5 · ledger rev 7 · compaction pending: no
recent: #9 141k · #8 120k · #7 96k · #6 70k · #5 31k
compact at 70% (setting session.compact_at): forge_do("session.compact", {"then": "…"})
```
Unknown sizes print `unknown (this engine does not report context)`.

`forge_read("session.ledger")` (also the body of `render_ledger`):
```
ledger · session #42 · rev 7 · updated 3m ago
goal: Make the terminal keep focus after Enter
phase: implementing (from planning: "plan approved by the user")
next: run cargo nextest -p forge-ui terminal
decisions:
  1. keep focus in TerminalView::show, not in Shell
questions:
  1. should Esc release focus?
files: crates/forge-ui/src/ide/terminal_view.rs, crates/forge-ui/tests/terminal.rs
tried:
  1. request_focus in shell.rs — lost on tab switch
```

`forge_do("session.ledger.patch", {"rev": 7, "phase": "testing", "reason": "fix done", "next": "run the terminal tests"})`: `ledger #42 rev 8 · phase testing · 1 decision, 1 open question`. Stale: `error stale · ledger is at rev 9; read session.ledger and patch again`.

`forge_do("session.handoff", {"brief": "finish: write the tests"})`:
```
handed off to session #43 "Make the terminal keep focus" (claude opus, build) · turn 1 started
session #42 is marked handed off; end your turn now.
watch: forge_wait(["session.turn.ended"], 55, session=43)
```

The seed the new session receives (prefix, not stored in its transcript; `seed_text`):
```
[forge] hand-off from session #42 "Make the terminal keep focus". You start fresh; this is what it knew.
ledger rev 7
goal: Make the terminal keep focus after Enter
phase: implementing
next: run cargo nextest -p forge-ui terminal
decisions:
- keep focus in TerminalView::show, not in Shell
questions:
- should Esc release focus?
files: crates/forge-ui/src/ide/terminal_view.rs, crates/forge-ui/tests/terminal.rs
last turns:
- turn 8 · you: add a test for Enter · answer: Added terminal_keeps_focus… (cut)
brief: finish: write the tests
Keep this ledger current with session.ledger.patch. Read session #42 only if this is not enough: forge_read("session.transcript", {"session": 42}).
```
The visible prompt of the new turn: `[hand-off from session #42] finish: write the tests`. Without a ledger the seed says `no ledger was kept; the brief and the last turns are all there is`.

`forge_do("session.compact", {"then": "run the terminal tests"})`:
`session #42 starts a fresh claude conversation at its next turn, from ledger rev 7 and the last 2 turns; "run the terminal tests" starts that turn when this one ends.` The compaction seed starts `[forge] this session was compacted: the engine conversation restarted at turn 9.` and has the same body.

Primer (C1), past the threshold (example ≈ 230 tokens, cap raised to 1,000 bytes):
```
[forge] project "Forge" #3 · session #42 · build · claude opus · context 141k of 200k (70%)
ledger rev 7 · implementing · next: run cargo nextest -p forge-ui terminal
Context is high: update the ledger (forge_do("session.ledger.patch", …)), then forge_do("session.compact", {"then": "<next step>"}) or forge_do("session.handoff", {"brief": "…"}).
Forge tools: forge_find("word") lists what you can read and do here; …
```
Below the threshold, the ledger line still shows when a ledger exists (≈ 30 tokens). Past 50 % with no ledger: `no ledger yet: forge_do("session.ledger.patch", {"goal": "…", "next": "…"})`.

`forge_read("settings")`:
```
settings · project 3 "Forge" · rev 12
dev.command = "cargo run -p forge-app"   project · not used yet (M8)
verify.commands = []   default · not used yet (M8)
pair.default = "none"   default · not used yet (M8)
session.compact_at = 70   default
workspace.grant = "none"   default · security, people only
```

`forge_do("settings.set", {"key": "dev.command", "text": "npm run dev"})`: `dev.command = "npm run dev" in project 3 (rev 13)` · `undo: forge_do("settings.set", {"key": "dev.command", "text": "cargo run -p forge-app"})` (or `{"key": …, "clear": true}` when it was unset).

Refusal: `error not_allowed · workspace.grant is a security setting; only people can change it` · `next: ask the user (Settings arrive in M8)`.

### 4.5 Settings registry (B-settings)

| Key | Kind | Class | Default | Layers | Live |
|---|---|---|---|---|---|
| `dev.command` | text ≤ 512 | ordinary | unset | app, project | no (the IDE reads it in M8) |
| `verify.commands` | list ≤ 10 × 512 | ordinary | empty | app, project | no (Hydra checks, M8) |
| `pair.default` | choice: `none` + built-in recipe ids | ordinary | `none` | app, project | no (M8) |
| `session.compact_at` | number 30..95 (%) | ordinary | 70 | app, project | yes (primer, C1) |
| `workspace.grant` | choice `none \| read \| write` | security | `none` | project | yes (`authorize`) |

Browser tools are not in the table yet (owner question 4). Secrets never go in settings (the Vault holds them); the registry has no secret kind.

---

## 5. Approvals (designed now, built after a canvas)

What exists: the composer's status slot (`StatusSlot`, one most-urgent line above the composer) and the plan card (`PlanWaiting`, approve a plan). Nothing lets a person approve one action.

Design:
1. `authorize` for `destructive` / `external`: if a window is watching approvals (the window's approval card subscribes to the `approval.*` hub kinds), the daemon stores a pending approval `{id, session, action id, one-line intent from the action's own render of its input, input, created}` and answers `needs_approval · approval #7 waits for the user` with `next: forge_wait(["approval.decided"], 55)`. With no window watching, the refusal stays as today, with the `person` path ("the user can do this in Source control → ⋯ → Discard").
2. The person answers in the composer status slot: a new `StatusSlot::Approval { text }` row above `PlanWaiting` with **Deny** and **Allow**, both `.protected()`. Allow runs the stored typed request as the agent (the actor scope), so the agent cannot swap the input after asking; the result goes into `approval.decided` (`approval #7 allowed · repo.discard · discarded hunk 3f2a9c0d`).
3. Pending approvals expire when the turn's cap is revoked (`approval #7 expired: the turn ended`). Deciding is `NotForAgents(PeopleOnly)`. Standing rules the owner writes (D158) arrive with the M8 grant screens.
4. A transcript line "You allowed: discard hunk 3f2a9c0d of src/lib.rs" uses the existing notice rendering.

New UI, therefore canvas-gated: the approval row in the status slot (layout, copy, the two buttons, several pending approvals), and the transcript wording. Planner "Needs you" and the phone come with M10/M13. Until the canvas is approved, `repo.discard`, `session.delete` and `session.rewind` stay refused for agents with the teaching text.

---

## 6. Agent IDs, popups and the ratchet

**Popups (U1).** `Walker.visit` keeps listing an interactive node's line but now also descends into its children, skipping `Label` and `TextRun` children (the widget's own text). A popup whose accessibility parent is the button shows indented under it. Consecutive view-only siblings with the same label collapse to one line (`view "window edge" ×8`).

**ID families** (dots for structure, `:<suffix>` for rows; path rows use the 16-hex FNV of the project-relative path, label = the path):

| Area | Owner | IDs |
|---|---|---|
| Window edges | U1 | `view_only(…, "window edge")` for the 8 resize handles in `chrome.rs` |
| Agent picker popup | U1 | `composer.agent.<agent id>`, `composer.model:<i>`, `composer.effort.<level>`, `composer.agent.add` |
| Composer plus / menu popups | U1 | `composer.plus.attach`, `composer.plus.mention`, `composer.goal` (exists), `composer.menu.<item>` |
| Project menu, popups, transcript blocks | U1 | `project.menu.<item>`, `transcript.copy:<turn>`, `transcript.checkpoint:<n>`, `plan.approve:<turn>` and `plan.reject:<turn>` (protected) |
| Index chip / install | U1 | remaining items in `index_chip.rs`, `index_install.rs` |
| IDE activity, bottom tabs, dev | U2 | `ide.activity.<view>`, `bottom.tab.<terminal\|problems\|tests\|output>`, `dev.start`, `dev.command` |
| Explorer, editor | U2 | `explorer.row:<hex>`, `explorer.toggle:<hex>`, `editor.tab:<hex>`, `editor.tab.close:<hex>`, `editor.text` (text input), `editor.crumb:<i>`, gutter `view_only` |
| Terminal view | U2 | `terminal.tab:<id>`, `terminal.new`, `terminal.close:<id>`, `terminal.view:<id>` |
| Source control | U2 | `scm.message`, `scm.commit` (action `repo.commit`), `scm.file:<hex>`, `scm.stage:<hex>` (`repo.stage`), `scm.unstage:<hex>`, `scm.discard:<hex>` (`repo.discard`, protected), `scm.hunk.stage:<hash>`, `scm.branch:<i>`, `scm.branch.new` |
| Heads panel, head diff | U2 | `head.row:<id>`, `head.diff:<id>`, `head.stop:<id>`, `head.merge:<id>` |
| Browser toolbar, devtools | U2 | `browser.back`, `browser.forward`, `browser.reload`, `browser.address`, `browser.device`, `browser.devtools.<tab>` |

Targets: after U1, `no_project` ≤ 1 and both Agentic screens ≤ 5; after U2, `ide_sample` ≤ 8. Whatever remains must be egui's own widgets (scroll bars), listed by kind in the slice report. To see the current unnamed list, run the ratchet with the baseline counts temporarily set to 0 (the assertion prints `details`), then restore the file.

---

## 7. Slices

Waves run in order; slices in one wave run in parallel with `isolation: worktree`. "Owns" = the only files the slice may edit.

**Every brief starts with:** fast-forward the worktree to `main` (`git merge --ff-only main`), build with `target\wt-<slice>`, no new comment lines (D144 ratchet), no `unwrap`/`expect` outside tests, no `unsafe`, nothing written outside `G:\Forge`, `cargo fmt --check`, `cargo clippy -p <touched crates> --all-targets -- -D warnings`, `cargo nextest run -p <touched crates>`. New insta snapshots are reviewed, not blindly accepted. Docs (`docs/*.md`) are not edited by slices.

**After each wave's merge the lead runs the full touched crates** (`cargo nextest run -p forge-core -p forge-daemon -p forge-mcp -p forge-ui -p forge-store -p forge-engines -p forge-app` as touched), because slices that pass alone can fail together: catalogue id uniqueness, the `forge_find` snapshot, `later_ids()` bound, the ratchet JSON, the drive-acceptance snapshots, the hard-coded-colour scan, the protected-destructive test and the IPC message snapshots.

### Wave 1

**N0 — foundation: wire 18, feature modules, exposure constants, BindCtx v2, `forge_find` summary** · rust-implementer · **hard** · ~900 lines, mostly declarations
- Owns `crates/forge-core/src/{ipc.rs, ipc_session.rs (new), ipc_settings.rs (new), ipc_editor.rs (new), ledger.rs (new, types only), settings.rs (new, types + empty table), ipc_term.rs, lib.rs}` and `crates/forge-core/src/snapshots/*ipc*`; `crates/forge-core/src/surface/{spec.rs, catalogue.rs, exposure.rs, mod.rs, target.rs (new), sessions.rs, projects.rs}` (BindCtx and constants only in the last two) and the new empty modules `surface/{engines, heads, repo, terminal, index, browser, editor, ledger, handoff, compact, settings}.rs`; `crates/forge-daemon/src/{server.rs (arms only), lib.rs (mod lines), client.rs (session, settings, editor helpers), surface_wire.rs (BindCtx/RenderCtx construction only), terminals.rs (keep and report `opened_by`)}` and new stub files `crates/forge-daemon/src/{transcript_wire, ledger_wire, handoff_wire, compact_wire, settings_wire, editor_wire}.rs` (each fn answers `IpcError` code `Internal` "not built yet"); `crates/forge-ui/src/agent/port.rs` and `crates/forge-ui/src/ide/terminal_view.rs` (only the `opened_by: None` literal fields); `crates/forge-mcp/src/entry_tools.rs`, `crates/forge-mcp/tests/{entry.rs, budget.rs}` and their snapshots.
- Exposure: every arm references a module constant; `request_cap` and `request_target` cover the three new variants; `NotForAgents::FileTools` for `Repo::Blob`.
- Tests (rewritten count-agnostic where they counted): `catalogue_ids_unique_and_well_formed`, `find_matches_id_feature_and_help` (no fixed counts), `features_list_every_feature_with_counts`, `exposure_names_only_catalogue_or_later_ids` (compares to module constants), `later_entries_only_shrink` (`later_ids().len() <= <count at N0>`, unique, none in the catalogue), `request_target_covers_new_variants`, `session_call_settings_call_editor_call_cross_the_wire`, updated `client_messages_snapshot` / `server_messages_snapshot`, `term_spec_without_opened_by_still_parses`; forge-mcp `forge_find_without_a_word_lists_features` (structure only), `forge_find_lines` (insta, now `forge_find("session.create")`), `tools_list_names_do_not_grow_with_the_catalogue` (insta of tool names per turn kind, the six kinds of `budget.rs`).
- Accept: workspace builds; `-p forge-core -p forge-mcp` green; `-p forge-daemon -p forge-ui` touched tests green; the catalogue still holds exactly the AN2 entries.

**S2 — store v5** · rust-implementer · normal · ~400 lines
- Owns `crates/forge-store/{migrations/0005_sessions_settings.sql (new), src/migrate.rs, src/sqlite.rs, src/lib.rs, tests/sqlite.rs}`. Default bodies on every new `Store` method, so the daemon's test fakes are not touched.
- Tests: `migrates_v4_to_v5_and_keeps_rows`, `ledger_put_checks_rev_and_reports_current`, `ledger_links_seeds_cascade_with_the_session`, `take_seed_returns_once`, `resume_token_ignores_turns_before_the_epoch` (a failed fresh turn without a token must not resume the old conversation), `turn_context_round_trips`, `settings_app_and_project_layers_share_one_rev_counter`, `put_setting_clear_and_stale`, `head_by_session_finds_the_head`; migrate tests updated to version 5.
- Accept: `-p forge-store` green; `-p forge-daemon` builds.

**S3 — context per model call** · rust-implementer · normal · ~200 lines + fixture snapshots
- Owns `crates/forge-core/src/engine.rs` (variant + `store_kind`), `crates/forge-core/tests/engine_events.rs`, `crates/forge-engines/src/{parse_claude.rs, canonical.rs, acp/*.rs (usage_update)}`, `crates/forge-engines/tests/{parsers.rs, snapshots/*}`, `crates/forge-ui/src/transcript/model.rs` (one arm).
- Claude: one `ContextUsed` per `assistant` message from `message.usage` (`input_tokens + cache_read_input_tokens + cache_creation_input_tokens`), `window` from `forge_engines::models::context_window`. ACP: `usage_update` `used` / `size`. Codex: none.
- Tests: `claude_assistant_usage_reports_context_per_call` (fixture `read-tool.ndjson`), `acp_usage_update_reports_context_and_window` (fake ACP), `context_used_is_not_a_transcript_block`, updated canonical snapshots.
- Accept: `-p forge-engines -p forge-core` green; `-p forge-ui` touched tests green.

**U1 — popups in snapshots + Agentic-screen agent IDs** · ui-builder · normal · ~350 lines
- Owns `crates/forge-ui/src/drive/snapshot.rs`, `crates/forge-ui/src/{chrome.rs, composer/agent_picker.rs, composer/mod.rs, popups.rs, project_menu.rs, transcript/blocks.rs, sessions.rs, title_bar.rs, index_chip.rs, index_install.rs, browser/banner.rs}`, `crates/forge-ui/tests/{drive_snapshot.rs, agent_ratchet.rs, agent_ratchet.json}`, `crates/forge-ui/tests/snapshots/drive_*` when they change. No visual change.
- Tests: `popup_items_are_listed_under_their_button` (small test UI with `egui::Popup` on a named button), `agent_picker_items_show_after_clicking_composer_agent` (HeadlessWindow on the sample shell, `Click composer.agent`, snapshot root `composer`), `repeated_view_only_siblings_collapse`, `plan_approve_is_protected`, ratchet counts down to the targets of §6.
- Accept: `-p forge-ui` green including `agent_ratchet`, `drive_acceptance`, `behaviour`, `ui` and the colour scan.

### Wave 2

**F0b — the door v2** · rust-implementer · **hard** · ~500 lines + tests
- Owns `crates/forge-daemon/src/{surface_wire.rs, hydra_wire.rs, repo.rs, turns.rs (only `project_busy_except`)}`, `crates/forge-daemon/tests/{surface.rs, common/mod.rs (one `pub mod harness;`), common/harness.rs (new)}`.
- Builds: `Caller::Agent{session, …}`; `prefetch_session` (input `session`, else own; `NotFound` with the next step; `is_head` via `head_by_session`); `BindCtx{root, caller, session}`; post-bind `check_target` (§4.3 rows); `self_service`; project-topic events for `forge_wait`; the `ACTOR` task-local around `handle_request` (read before any `spawn_blocking`); `RepoService::mutate` uses `project_busy_except(project, current_actor())`; cross-session counter; `RenderCtx.caller`. `harness.rs` holds the AN1 test harness (recording driver, `agent(session, mode) -> (cap, turn)`, `act`, `read`, `wait`) for wave-3 tests.
- Tests: `agent_cannot_name_a_session_in_another_project`, `self_service_patch_passes_in_plan_mode`, `write_to_a_users_terminal_is_refused`, `closing_another_sessions_tab_is_refused`, `own_turn_does_not_block_own_repo_commit_but_another_session_does`, `actor_is_none_for_people_and_typed_requests`, `wait_delivers_own_project_topic_events_only`, `ninth_cross_session_call_is_refused`; existing `surface.rs` tests moved onto the harness and still green.
- Accept: `-p forge-daemon` green.

**L0 — ledger logic and seed text** · rust-implementer · normal · ~300 lines
- Owns `crates/forge-core/src/ledger.rs`, creates repository-root `NOTICE` (KiroCrew credit, Apache-2.0, "session ledger behaviour").
- Tests: `phase_change_needs_a_reason`, `apply_adds_resolves_and_drops_oldest_past_the_bounds`, `clamp_on_read_cuts_planted_long_fields`, `seed_text_fits_6000_bytes_and_says_when_there_is_no_ledger` (insta), `render_ledger` (insta), `ledger_line_fits_160_bytes`.
- Accept: `-p forge-core` green.

**U2 — IDE, browser and heads agent IDs; destructive controls protected** · ui-builder · normal · ~400 lines
- Owns `crates/forge-ui/src/{ide/*.rs, ide/explorer/*, ide/scm/*, editor/*, heads_panel.rs, heads/*, browser/{toolbar.rs, devtools.rs, mod.rs, tab_strip.rs}}`, `crates/forge-ui/tests/{agent_protected.rs (new), agent_ratchet.json}`, `crates/forge-ui/tests/snapshots/drive_*` when they change.
- Tests: `controls_running_destructive_external_or_admin_actions_are_protected` (walk the four ratchet screens; for each mark with an action in the catalogue, class ∉ {read, write} ⇒ protected; actions not yet in the catalogue must be in `later_ids()`), `scm_controls_name_their_actions`, ratchet down to the §6 target.
- Accept: `-p forge-ui` green.

### Wave 3 (vertical areas; may run as two batches, no file overlaps)

**A-sessions — sessions, transcript, engines, project.open** · rust-implementer · normal · ~600 lines
- Owns `crates/forge-core/src/surface/{sessions.rs, projects.rs, engines.rs}`, `crates/forge-daemon/src/transcript_wire.rs`, `crates/forge-daemon/tests/surface_sessions.rs` (new).
- `session.send` builds `StartTurn` from `TargetSession.row.settings` (the window's `start_turn_from_settings` rule, written again in forge-core as `StartTurn::from_settings`) and prefixes `[from session #<caller>] `. Transcript fold pages through `events_after(topic)` 2,000 at a time.
- Tests: forge-core `session_entries_bind_and_render` (insta per entry), `send_refuses_self_and_heads`, `transcript_renders_turns_tools_and_cuts` (insta); daemon `agent_sends_to_a_session_waits_and_reads_its_transcript`, `rename_and_interrupt_through_tools`, `delete_and_rewind_need_approval_for_agents_and_work_for_people`, `engines_and_agent_options_render`, `project_open_needs_the_write_grant`, `session_errors_teach` (insta).
- Accept: green; the sessions area's main job driven through tools alone.

**A-repo — source control** · rust-implementer · normal · ~400 lines
- Owns `crates/forge-core/src/surface/repo.rs`, `crates/forge-daemon/tests/surface_repo.rs` (new; a temp git repo under the scratch base).
- Tests: `agent_stages_two_named_hunks_and_commits` (forge_batch-shaped sequence of `act`s), `stage_with_a_changed_diff_is_stale`, `stage_answers_with_an_unstage_undo`, `discard_needs_approval_and_names_the_window_path`, `status_and_diff_render` (insta), `branch_create_and_switch_refused_when_dirty`, `repo_errors_teach` (insta).
- Accept: green.

**A-terminal — terminals, including the user's** · rust-implementer · normal · ~450 lines
- Owns `crates/forge-core/src/surface/{terminal.rs, ansi.rs (new)}`, `crates/forge-daemon/tests/surface_terminal.rs` (new).
- `terminal.run`/`open` bind joins `cwd` to the root, refuses absolute paths and `..`, sets `opened_by` from `BindCtx.caller`, size 120×40, kind `Task` / `Shell`.
- Tests: forge-core `ansi_strips_csi_osc_and_keeps_the_last_carriage_return_segment`, `output_tail_and_grep` (insta); daemon `agent_runs_a_command_waits_for_exit_and_reads_the_last_error_line` (Windows `cmd /c` and Unix `sh -c` twins behind `#[cfg]`), `agent_reads_the_users_terminal_but_cannot_type_into_it`, `cwd_outside_the_project_is_refused`, `terminal_errors_teach` (insta).
- Accept: green.

**A-misc — index, heads, browser tabs** · rust-implementer · normal · ~350 lines
- Owns `crates/forge-core/src/surface/{index.rs, heads.rs, browser.rs}`, `crates/forge-daemon/tests/surface_misc.rs` (new).
- Tests: `index_status_and_refresh_through_tools` (fake index of AN1 tests), `lead_reads_its_heads_diff_and_head_transcript`, `head_diff_of_another_leads_head_is_not_found`, `browser_tabs_list_owner_and_close_only_own_tab`, renders (insta), `misc_errors_teach` (insta).
- Accept: green.

**A-editor — "open this file at a line for the user"** · rust-implementer (UI part follows the existing editor; no new visuals) · normal · ~300 lines
- Owns `crates/forge-core/src/surface/editor.rs`, `crates/forge-daemon/src/editor_wire.rs`, `crates/forge-daemon/tests/surface_editor.rs` (new), `crates/forge-ui/src/{agent/state.rs (handle `editor.open` events), ide/mod.rs (`pub fn reveal(&mut self, path: &Path, line: Option<u32>)`), editor/view.rs (scroll and caret to a line)}`, `crates/forge-ui/tests/editor_open.rs` (new).
- Path must be project-relative, inside the root, and exist; the window ignores events older than 30 s or for another project, then switches to IDE (owner question 3) and reveals the line.
- Tests: `editor_open_publishes_one_event_with_path_and_line`, `editor_open_refuses_paths_outside_the_project`; forge-ui `live_editor_open_event_reveals_the_line_in_ide`, `stale_or_other_project_editor_open_is_ignored`.
- Accept: green.

**B-ledger — ledger and context** · rust-implementer · normal · ~400 lines
- Owns `crates/forge-core/src/surface/ledger.rs`, `crates/forge-daemon/src/ledger_wire.rs`, `crates/forge-daemon/tests/surface_ledger.rs` (new).
- `PatchLedger` loads, applies (L0), clamps, writes with `expected_rev`, publishes `ledger.changed`. `Context` combines `turn_contexts`, the last `ContextUsed` window or `context_window`, `context_epoch`, `peek_seed`, ledger rev and `session.compact_at` (default 70 until B-settings merges; it reads the setting through the store row directly).
- Tests: `plan_mode_agent_patches_its_own_ledger`, `patch_with_an_old_rev_is_stale`, `phase_change_without_reason_teaches`, `ledger_is_deleted_with_the_session`, `context_reports_unknown_for_engines_without_sizes`, renders (insta).
- Accept: green.

**B-settings — settings store, resource and action; workspace grant** · rust-implementer · normal · ~450 lines
- Owns `crates/forge-core/src/{settings.rs, surface/settings.rs}`, `crates/forge-daemon/src/{settings_wire.rs, surface_wire.rs (Caller grant + `authorize` uses it)}`, `crates/forge-daemon/tests/surface_settings.rs` (new).
- Tests: `settings_set_refuses_a_security_key_for_agents` (**AN4 acceptance, part 2**), `people_can_set_security_keys`, `agent_cannot_write_the_app_layer`, `project_value_overrides_app_which_overrides_default`, `set_answers_with_an_undo_call`, `set_with_an_old_rev_is_stale`, `wrong_kind_teaches_the_expected_kind`, `read_grant_lets_an_agent_read_another_project_but_not_write`, `registry_keys_match_the_settings_set_enum`, renders (insta).
- Accept: green.

### Wave 4

**H1 — hand-off and fork** · rust-implementer · **hard** · ~450 lines
- Owns `crates/forge-core/src/surface/handoff.rs`, `crates/forge-daemon/src/handoff_wire.rs`, `crates/forge-daemon/tests/surface_handoff.rs` (new).
- Hand-off: refuse when the source has open heads; create the session (or check `to` is in the project, not running, not a head), apply engine/model/mode overrides through `TurnService::update_session`, copy the ledger (phase "handed over", next from the brief), `set_seed(fresh = false)` with `seed_text`, `add_session_link(handoff)`, start the turn with the visible prompt, notices in both chats, publish `session.handed_off`. Fork: same without marking the source and without a turn unless a brief is given.
- Tests: `handoff_creates_session_copies_ledger_writes_seed_and_starts_a_turn`, `handoff_to_a_named_idle_session`, `handoff_refused_with_open_heads`, `handoff_counts_toward_the_cross_session_limit`, `fork_copies_ledger_without_marking_the_source`, `handoff_errors_teach` (insta).
- Accept: green.

**C1 — compaction, seed consumption, context recording, primer** · rust-implementer · **hard** · ~450 lines
- Owns `crates/forge-daemon/src/{turns.rs, compact_wire.rs}`, `crates/forge-core/src/surface/{compact.rs, primer.rs}` (+ primer snapshot), `crates/forge-daemon/tests/{surface_compact.rs (new), primer.rs}`.
- Turn start: `take_seed` after the busy checks; `fresh` ⇒ `resume = None`; seed goes right after the primer (outermost) and is never in `TurnStarted.prompt`; after `begin_turn`, `fresh` ⇒ `set_context_epoch(n)` and a `session.compacted` event plus notice. Run loop: keep the last `ContextUsed` and `set_turn_context` at turn end. Turn end: a stored `then` starts the follow-up turn through `start_turn` with the session's settings. Primer: `PrimerFacts` gains `context: Option<(u64, Option<u64>)>`, `compact_at_pct: u8`, `ledger: Option<String>`; `PRIMER_MAX_BYTES` 1,000.
- Tests: `compact_restarts_the_engine_conversation_at_the_next_turn` (the recorded `TurnRequest.resume` is `None` and the prompt starts with the seed), `seed_is_not_in_the_transcript`, `compact_then_starts_the_follow_up_turn`, `failed_fresh_turn_does_not_resume_the_old_conversation`, `primer_shows_context_and_compaction_hint_past_the_threshold`, `primer_shows_the_ledger_line`, `primer_fits_1000_bytes` (insta), `context_tokens_recorded_from_context_used`.
- Accept: green; slice report includes read-only `claude --help` / `codex --help` lines about `--fork-session` and `/compact` if the CLIs are installed.

### Wave 5

**T1 — AN3 acceptance end to end** · test-engineer · normal · ~350 lines
- Creates `crates/forge-app/tests/catalogue_e2e.rs` (pattern of `surface_e2e.rs`: in-process daemon, holding fake driver, real `forge mcp-serve` with the turn's cap).
- Test `scripted_agent_drives_each_area_through_tools`: `forge_find()` lists the features; sessions (create, send, wait, transcript), repo (diff, two hunks staged in one `forge_batch`, commit), terminal (run, wait exited, output grep), index status, engines, browser.tabs (no window: empty list, no error), editor.open (event recorded), settings read. Asserts the tool list equals the pinned names.
- Accept: **AN3 accept met**; docs-keeper then writes D-rows and ROADMAP evidence.

**T2 — AN4 acceptance: hand-off without the old transcript** · test-engineer · normal · ~300 lines
- Creates `crates/forge-app/tests/handoff_e2e.rs`.
- Test `handoff_new_session_finishes_from_the_ledger_alone`: user turn 1 in session A says "Write DONE.txt with the code word. The code word is heron-7." Scripted agent A (over A's `mcp-serve`) patches the ledger (goal, next, decision "code word is heron-7 (from the user)") and calls `session.handoff {brief: "finish: create DONE.txt"}`, then ends its turn. The driver records B's `TurnRequest`: its prompt contains the seed with goal and code word and **does not** contain A's user prompt sentence. Scripted agent B takes the code word only from its own prompt (regex), writes `DONE.txt`, patches its ledger to phase `done` with a reason, ends its turn. Asserts: `DONE.txt == "heron-7"`; B made no `session.transcript` read (the daemon's `Read` log for B's cap); A's transcript header says "handed off to #B"; both chats have the notice lines.
- Tests also: `handoff_without_ledger_says_so_in_the_seed`, `agent_settings_set_on_a_security_key_is_refused_over_mcp`.
- Accept: **AN4 accept met**.

### Gated wave (after the approval canvas is approved)

**G1 — approvals, daemon and core** · rust-implementer · normal · ~400 lines. Owns `crates/forge-core/src/surface/approval.rs` (new), `crates/forge-daemon/src/approvals.rs` (new), `surface_wire.rs`, `server.rs` (one arm), `ipc.rs` (protocol 19). Tests: `destructive_action_waits_for_a_person_when_a_window_watches`, `allow_runs_the_stored_input_as_the_agent`, `deny_and_expiry_answer_the_waiting_agent`, `agents_cannot_decide`.

**G2 — the approval row** · ui-builder · normal · ~300 lines. Owns `crates/forge-ui/src/agent/state.rs`, `crates/forge-ui/src/composer/mod.rs`, a new `crates/forge-ui/tests/approvals.rs`. Builds exactly the approved canvas; Allow/Deny protected.

### Parallelism at a glance

| Wave | Slices |
|---|---|
| 1 | N0 ∥ S2 ∥ S3 ∥ U1 |
| 2 | F0b ∥ L0 ∥ U2 |
| 3 | A-sessions ∥ A-repo ∥ A-terminal ∥ A-misc ∥ A-editor ∥ B-ledger ∥ B-settings |
| 4 | H1 ∥ C1 |
| 5 | T1 ∥ T2 |
| G | G1 → G2 (after canvas) |

Shared files touched by more than one slice, always in different waves: `surface/sessions.rs`, `surface/projects.rs` (N0, A-sessions); `surface_wire.rs` (N0, F0b, B-settings, G1); `turns.rs` (F0b, C1); `ledger.rs` (N0, L0); `settings.rs` (N0, B-settings); `ide/terminal_view.rs` (N0, U2); `ide/mod.rs`, `editor/view.rs` (U2, A-editor); `agent/state.rs` (A-editor, G2); `composer/mod.rs` (U1, G2); `agent_ratchet.json` (U1, U2); `server.rs`, `ipc.rs` (N0, G1). Each surface module and each `*_wire.rs` stub has one owner per wave.

---

## 8. Risks

| Risk | Mitigation |
|---|---|
| N0 is large and blocks everything | Declarations only, no behaviour; the reviewer checks it before wave 2 starts. |
| Slices pass alone and fail together | Lead runs the touched crates in full after each merge; the count-dependent tests are made count-agnostic in N0. |
| The ledger is only as good as what the agent writes | Primer nudges (ledger line, threshold hint); T2 proves the path; the seed always adds the last turns and the brief. |
| Context size is unknown for Codex and approximate before S3 lands | The threshold hint shows only when a per-call size is known; unknown is printed as unknown, never guessed. |
| A fresh conversation loses nuance the engine remembered | Optional and explicit (`session.compact`); transcript and checkpoints stay; the seed points to `session.transcript`. |
| Agent-to-agent loops spend tokens | 8 cross-session calls per turn; running sessions answer `Busy`; visible `[from session #]` marker. |
| The user's terminal can show secrets printed there | Read-only for agents, capped lines, never logged by Forge; owner question 2. |
| `editor.open` replays after a restart | The window acts only on live events younger than 30 s for the open project. |
| A task-local does not cross `spawn_blocking` / `tokio::spawn` | Read `current_actor()` before spawning; test `actor_is_none_for_people_and_typed_requests`. |
| Repo exemption lets an agent commit while its own turn writes | Intended (it is the writer); other sessions' turns and rewinds still block. |
| Default bodies on `Store` hide a missing implementation | `SqliteStore` overrides all of them, each with a test in S2. |
| `session.transcript` on very long sessions | Paged fold, text cap, `before` cursor. |
| Prompt growth (seed ≤ 6,000 bytes, primer ≤ 1,000) | Seed only on the first turn after a hand-off or compaction; owner question 5. |
| Hunk ids differ between unstaged and staged sides | The stage answer says to read `repo.diff` with `staged: true` for the unstage id; test covers it. |
| Destructive actions stay refused until G1/G2 | Teaching text names where the person does it in the window. |
| Protocol 18 refuses older windows | Normal for a protocol bump; the exe and daemon ship together. |
| `pair.default`, `dev.command`, `verify.commands` are stored but unused until M8 | Marked "not used yet (M8)" in the resource, so no one is misled. |

## 9. Alternatives rejected (one line each)

- Each feature slice editing `exposure.rs` and `catalogue.rs` — parallel slices would collide; module constants and empty arrays instead.
- An `actor` field on `RepoRequest` — 37 construction sites in 8 files; a task-local set only by the door.
- Settings in `.forge/settings.toml` — agents can edit project files, so a security key there could be changed without `settings.set`.
- KiroCrew's append-only fold for the ledger — more machinery than one row with a revision for the same behaviour.
- Claude's own `/compact` — must start the prompt (Forge prefixes it), Claude-only, a hidden summarisation call; owner question 6.
- Codex app-server compaction — a second Codex integration for one feature.
- `forge-term` in the daemon for terminal text — a heavy dependency where a small stripper gives agents what they need.
- A `context_tokens` field on `TokenUsage` — 15 struct-literal sites; a new event instead.
- New native tools for sessions or repo — the largest turn kind is near the 3,000-token budget; everything goes through the entry tools.
- A blocking approval inside `forge_do` — would hang a tool call past the 55 s ceiling; approvals answer at once and use `forge_wait`.
- Partial session settings in `session.update` — needs merge logic the window does not use; rename only, and engine/model per hand-off.
- An always-on window push channel for `editor.open` — the hub already reaches the window.
- `session.read` as a resource id — resources are nouns; `session.transcript`.

## 10. Open questions for the owner

| # | Question | Recommended |
|---|---|---|
| 1 | The approval row in the composer's status slot (Allow / Deny for one destructive or external action) is new UI. May the ui-builder make a canvas for it after AN4? Until then agents stay refused for discard, delete and rewind. | Yes, canvas right after AN4. |
| 2 | May agents read the output of **your** terminals in the same project (not type into them or close them)? Output can include anything you printed. | Yes, read-only, same project only. |
| 3 | When an agent calls `editor.open`, should the window switch to the IDE layout and jump to the line, or only open the tab quietly? | Switch to IDE and jump, only when the window shows that project. |
| 4 | `docs/plans/agent-native.md` §3 lists "browser tools" as an ordinary setting, but D158 makes network switches admin (today's `Browser::Admin::SetEnabled` is people-only). Which class? | Security (people-only), matching D158. |
| 5 | The primer grows to about 250 tokens on turns past the context threshold, and every turn with a ledger gets a one-line ledger summary (about 30 tokens). Accept? | Yes. |
| 6 | `session.compact` starts a fresh engine conversation seeded from the ledger for every engine, instead of Claude's own `/compact` summary. Accept, and revisit after the benchmark? | Yes. |
| 7 | Agents in Build turns may message, hand off to and fork other sessions of the same project, up to 8 times per turn, each visible as `[from session #N]`. Accept? | Yes. |

**Answers (owner, 2026-12-05):** "I accept all seven recommended answers." Questions 1 to 7 are settled as the Recommended column says.

**AN5 (owner, 2026-12-05):** "we'll skip on this." The benchmark baseline is not run; after AN4 the work goes back to M7.5 S5. Record as a D-row in the wrap-up docs pass.
