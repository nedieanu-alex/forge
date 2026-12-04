# AN1 + AN2 — the agent surface and `forge_ui_*`

Status: **implementation plan, 2026-12-04.** Parent plan: `docs/plans/agent-native.md` (§2, §4, §6). Nothing here is built. Prerequisite: **AN0 is merged** (the uncommitted WebView2 browser diff, protocol 14). Every slice branches from that `main`.

## Goal

AN1 gives agents one door into Forge: a catalogue in `forge-core::surface`, `Request::Act` / `Request::Read` / `Request::Wait` that reach the same daemon handler as the typed requests, five always-present entry tools, a short per-turn primer, a compile-time check that every `Request` variant is decided, and a test that keeps `tools/list` under budget.

AN2 lets an agent read and operate the Forge window through the egui accessibility tree (`forge_ui_*`), with stable agent IDs on the title bar, sessions and composer, a ratchet on unnamed controls, and the same code running headless in tests.

## Acceptance (from `docs/plans/agent-native.md` §6; ROADMAP M7.5 points there)

- **AN1:** an agent lists the catalogue and calls one read and one action end to end (scripted model). Plus the principle checks that land with it: P1 compile check (no wildcard over `Request`), P5 error snapshots for every error the first entries return, P6 `tools/list` budget test.
- **AN2:** an agent reports every disabled control on the Agentic screen; the "My tabs" bug is reproduced or explained through the tools. Plus P3 control ratchet and P7 "protected controls can't be clicked through `forge_ui_*`" (tests).

Evidence for both goes into ROADMAP M7.5 as test names (rule 7). The real-exe check for AN2 is one owner-run snapshot in the Forge project at the next checkpoint, not a loop.

## Facts checked in the code and the pinned crates

| Question | Answer | Where |
|---|---|---|
| How the daemon dispatches | One `handle_request(shared, connection, req)` with an exhaustive `match`, private to `server.rs`; each request runs in its own task (`handle_one_request`). | `crates/forge-daemon/src/server.rs:610` |
| How a turn cap is minted and checked | `McpCaps::mint(lead, scope)` per turn, revoked at turn end; `caps.scope(cap)` / `caps.lead(cap)` resolve it; the daemon trusts only its own `CapEntry.scope`, never the `--tool-groups` argv. | `hydra_wire.rs:35-101`, `turns.rs:811-849` |
| How engines get the MCP server | `McpAttach{cap, scope}` → claude `--mcp-config` + `--allowedTools` from `scope.engine_tool_names()`, codex `-c mcp_servers.forge.*` + `enabled_tools` from `scope.tool_names()`, ACP `mcpServers`. One scope value drives all three. | `forge-engines/src/backend.rs:96-116`, `registry.rs:282-330` |
| Daemon → window push | `BrowserRequest::HostViews` turns a window connection into a push stream (`PendingStream::Views`); `ViewHosts::open_view` answers `NoWindow` when no live window. The window answers through separate requests (`ViewFailed`). | `server.rs:953`, `browser_wire.rs:42-95`, `forge-app/src/browser_link.rs:599` |
| Where a prompt prefix goes | `turns.rs:716-743` prefixes mode text, rewind note, Hydra notices and the lead prefix; `TurnStarted` stores `start.prompt` (the user's text), so prefixes never show in the transcript. Every engine receives the same `TurnRequest.prompt`. | `turns.rs:716`, `turns.rs:961` |
| Accesskit tree without a screen reader | `egui::Context::enable_accesskit()` (public) makes every pass build the tree; `end_pass` puts a **full** tree (not a diff) in `FullOutput.platform_output.accesskit_update`. eframe only enables it on `InitialTreeRequested` and **disables it on `AccessibilityDeactivated`**. In a headless `Context` the same call works and `run_ui` returns the tree. | egui 0.38.0 `context.rs:573-586, 3215-3240, 4269-4277`; eframe 0.38.0 `native/winit_integration.rs:203-224` |
| egui node id ↔ `egui::Id` | `NodeId == Id::value()` (u64). Converting back needs `unsafe Id::from_high_entropy_bits` (workspace denies unsafe), so compare `u64`s instead. | `id.rs:159-184` |
| Stable author ID on a widget | `accesskit::Node::set_author_id(String)` exists in accesskit 0.25.2 ("for automated testing"); set it through `ctx.accesskit_node_builder(response.id, \|n\| …)` after `response.widget_info(…)`. **Custom widgets made with `ui.interact` + painter have no node at all until `widget_info` is called** ("Only widgets that report WidgetInfo do"). Forge's title bar, sessions rows and composer buttons are all of that kind. | accesskit `lib.rs:2133`; egui `context.rs:4247-4259`, `response.rs:993-1069`; `forge-ui/src/title_bar.rs:255-560` |
| Containers / regions | Every `Ui` gets a `GenericContainer` node keyed by `ui.unique_id()`; widgets parent to it. | egui `ui.rs:199-208, 1080` |
| Interactive widgets that have no node | `ctx.viewport(\|v\| v.prev_pass.widgets.layers())` lists every widget's `id`, `sense`, `enabled`, `visible`, `interact_rect` after a pass (`this_pass` is swapped into `prev_pass` at `end_pass`). That is what the ratchet counts. | `widget_rect.rs:9-155`, `context.rs:3270` |
| What a click actually hit | `ctx.interaction_snapshot(\|s\| s.clicked / s.drag_started)` gives the `Id` that egui's own hit-testing chose. | `interaction.rs:13-56` |
| Injecting input into the running eframe app | `eframe::App::raw_input_hook(&mut self, ctx, &mut RawInput)` (documented for injecting events) and `App::output_hook(&mut self, ctx, &mut FullOutput)` (runs after each pass, before commands are applied and painting). Neither runs while the window is hidden. Another task wakes the UI with `ctx.request_repaint()`. | eframe `epi.rs:278-308` |

**Not verified (fallback given):**
1. Whether egui drops injected key/text events when `RawInput.focused == false`. Fallback: the driver sets `raw.focused = true` on the passes it drives.
2. Whether injected pointer events on the frameless title bar's drag area start a real OS window drag. Fallback (cheap, do it anyway): `output_hook` removes `ViewportCommand::{StartDrag, Close, Minimized, Maximized, Fullscreen}` from the root viewport output while an agent job is running.
3. Whether layer transforms exist anywhere in Forge (bounds are layer-local). None found; the driver assumes identity transforms and reports `Hit::Other` if hit-testing disagrees.
4. Token counts. The budget test uses bytes ÷ 4; no tokenizer dependency.

## Decisions taken in this plan (to record as D-rows at merge; numbers assigned then)

- Catalogue entries are `const` tables of `ActionSpec` / `ResourceSpec` / `EventSpec` with `bind` and `render` function pointers. `bind` turns JSON input into the **typed** `Request`; the daemon then calls the same `handle_request`. That is how "both encodings reach the same handler" is literal.
- Protocol 15 (AN1: `Act`, `Read`, `Wait`), protocol 16 (AN2: `Ui`, `UiHost`, `UiAnswer`, `ServerMsg::UiCall`).
- `--tool-groups` becomes a composable comma list (`heads,index,build,browser_full,ui_drive`), any order, no duplicates, `index` required; the old six strings still parse.
- The primer is a prompt prefix (all engines, one place), only on turns that have the Forge MCP server.
- `forge_find` and `forge_batch` run inside `forge mcp-serve` (the catalogue is compiled in); `forge_read` / `forge_do` / `forge_wait` go to the daemon.
- Accesskit is enabled on demand by the driver (per job) and in tests, never left on while idle (idle CPU ≈ 0 budget).
- `ui` access comes from a per-project store key `ui.access:<project id>` = `off | read | drive`, default `off`; heads never get it; Plan/Ask turns get at most `read`.
- "Which catalogue action ran" is observed by the daemon: while a `forge_ui_*` call is in flight, every user-actor (no cap) request whose exposure is an action is appended to that call's `ran` list.

## Hard constraints for every slice

- **No new comment lines** (D144 ratchet `comment_lines_never_grow_per_crate` fails on any net growth per crate, doc comments included). Names and types carry meaning; decisions go to `docs/DECISIONS.md`.
- No `unwrap`/`expect` outside tests; `thiserror` in libraries; no `unsafe`.
- Nothing written outside `G:\Forge`; tests use `CARGO_TARGET_TMPDIR`; screenshots are returned as bytes, never written.
- Per-worktree target dir `target\wt-<slice>`; run only the touched crates' tests (`cargo nextest run -p <crate>`), plus `cargo fmt --check` and `cargo clippy -p <crates> --all-targets -- -D warnings`.
- A slice that adds a variant to `Request`, `Reply` or `ServerMsg` also adds the stub arm everywhere a match over it is exhaustive (daemon `handle_request`, client `read_loop`), so `main` always compiles.
- New insta snapshots are reviewed, not blindly accepted.

---

## 1. Public types and signatures

### 1.1 `forge-core::surface` (new module, `crates/forge-core/src/surface/`)

```rust
// surface/spec.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class { Read, Write, External, Destructive, Admin }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope { App, Project, Site, Session }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undo { None, Token, Checkpoint }

pub struct BindCtx { pub project: ProjectId }
pub struct RenderCtx { pub now_ms: UnixMs, pub rev: u64, pub only_project: Option<ProjectId> }

pub struct ActionSpec {
    pub id: &'static str,                 // "session.create"
    pub feature: &'static str,            // "sessions"
    pub help: &'static str,               // one line, ≤ 80 chars
    pub class: Class,
    pub scope: Scope,
    pub input: Schema,
    pub output: &'static str,             // "session id"
    pub example: &'static str,            // JSON text; must validate against `input`
    pub errors: &'static [SurfaceErrorCode],
    pub undo: Undo,
    pub bind: fn(&serde_json::Value, &BindCtx) -> Result<Request, SurfaceError>,
    pub render: fn(Reply, &RenderCtx) -> Result<ActOutcome, SurfaceError>,
}

pub struct ResourceSpec {
    pub id: &'static str,                 // "sessions"
    pub feature: &'static str,
    pub help: &'static str,
    pub scope: Scope,
    pub params: Schema,                   // the catalogue adds limit / after / format
    pub fields: &'static [&'static str],
    pub bind: fn(&serde_json::Value, &BindCtx) -> Result<Request, SurfaceError>,
    pub render: fn(Reply, &serde_json::Value, &RenderCtx) -> Result<ReadOutcome, SurfaceError>,
}

pub struct EventSpec {
    pub topic: &'static str,              // "session.turn.ended"
    pub feature: &'static str,
    pub help: &'static str,
    pub hub_kind: &'static str,           // "turn.ended"
    pub render: fn(&Event) -> Option<String>,   // ids and counts only, never prompt/file text
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActOutcome { pub text: String, pub data: serde_json::Value, pub undo: Option<String> }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadOutcome { pub text: String, pub data: serde_json::Value, pub rev: u64, pub more: Option<String> }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitOutcome { pub lines: Vec<String>, pub timed_out: bool, pub rev: u64 }
```

```rust
// surface/schema.rs — the D152 subset, const-constructible
pub struct Schema { pub props: &'static [Prop] }
pub struct Prop { pub name: &'static str, pub ty: Ty, pub required: bool, pub help: &'static str }
pub enum Ty {
    Str { max_len: u32 },
    Enum(&'static [&'static str]),
    Int { min: i64, max: i64 },
    Num { min: f64, max: f64 },
    Bool,
    StrList { max_items: u32, max_len: u32 },
    IntList { max_items: u32, min: i64, max: i64 },
}
impl Schema {
    pub const EMPTY: Schema;
    pub fn check_subset(&self) -> Result<(), &'static str>;        // ≤ 32 props, names [a-z_]{1,32}, unique
    pub fn validate(&self, input: &serde_json::Value) -> Result<(), SchemaViolation>;
    pub fn to_json_schema(&self) -> serde_json::Value;             // type object, additionalProperties false
    pub fn signature(&self) -> String;                             // "limit?: 1..100, after?: int"
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaViolation {
    NotObject, Unknown { field: String }, Missing { field: String },
    WrongType { field: String, expected: &'static str },
    OutOfRange { field: String, min: String, max: String },
    NotInEnum { field: String, allowed: Vec<String> },
    TooLong { field: String, max: u32 }, TooMany { field: String, max: u32 },
}
```

`&'static` tables are enough for AN1; M8.5 plugins add an owned schema form when they need it (rejected below).

```rust
// surface/error.rs — P5
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceErrorCode {
    UnknownAction, UnknownResource, UnknownTopic, BadInput, NotAllowed, NeedsGrant,
    NeedsApproval, NotFound, Stale, Busy, NoWindow, Unavailable, Internal,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{}: {message}", code.as_str())]
pub struct SurfaceError {
    pub code: SurfaceErrorCode,
    pub message: String,                                  // one line
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub valid: Vec<String>,                               // valid values or fields
    pub example: Option<String>,                          // a call that works
    pub next: Option<String>,                             // the next step, when there is one
}
impl SurfaceError {
    pub fn to_text(&self) -> String;
    pub fn bad_input(id: &str, violation: &SchemaViolation, schema: &Schema, example: &str) -> Self;
    pub fn unknown(code: SurfaceErrorCode, asked: &str, known: &[&str]) -> Self; // nearest 3 by edit distance
}
pub fn nearest<'a>(asked: &str, known: &[&'a str], n: usize) -> Vec<&'a str>;     // our own Levenshtein
```

```rust
// surface/catalogue.rs
pub struct Catalogue { pub actions: Vec<&'static ActionSpec>, pub resources: Vec<&'static ResourceSpec>, pub events: Vec<&'static EventSpec> }
pub fn catalogue() -> &'static Catalogue;                                // LazyLock over each feature's tables
impl Catalogue {
    pub fn action(&self, id: &str) -> Result<&'static ActionSpec, SurfaceError>;
    pub fn resource(&self, id: &str) -> Result<&'static ResourceSpec, SurfaceError>;
    pub fn event(&self, topic: &str) -> Result<&'static EventSpec, SurfaceError>;
    pub fn find(&self, query: Option<&str>, feature: Option<&str>) -> Vec<FindLine>;
}
pub struct FindLine { pub kind: FindKind, pub id: &'static str, pub signature: String, pub output: &'static str, pub class: Option<Class>, pub help: &'static str }
pub enum FindKind { Read, Do, Wait }

// surface/primer.rs
pub struct PrimerFacts<'a> { pub project: &'a str, pub project_id: ProjectId, pub session: SessionId, pub mode: AgentMode, pub engine: &'a str, pub context_tokens: Option<u64> }
pub fn primer(facts: &PrimerFacts<'_>) -> String;   // ≤ 700 bytes
```

First feature tables (AN1): `surface/projects.rs` (resource `projects`), `surface/sessions.rs` (resource `sessions`, action `session.create`, event `session.turn.ended`). IDs are `pub const` (`sessions::SESSION_CREATE`, …) so the exposure map below cannot typo them.

### 1.2 The compile-time check (`surface/exposure.rs`)

```rust
pub enum Exposure {
    Action(&'static str),          // in the catalogue
    Resource(&'static str),        // in the catalogue
    NativeTool(&'static str),      // existing MCP name: subagent_*, codegraph_explore, browser_*
    LaterAction(&'static str),     // planned id, AN3; listed in later::ALL
    LaterResource(&'static str),
    NotForAgents(NotForAgents),
    Door,                          // Act, Read, Wait, Ui
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotForAgents { Transport, WindowHost, LiveStream, PeopleOnly, Admin, Install, Desktop, UserTabs }
impl NotForAgents { pub fn reason(self) -> &'static str; }

#[deny(clippy::wildcard_enum_match_arm, clippy::match_wildcard_for_single_variants)]
pub fn exposure(req: &Request) -> Exposure;            // nested exhaustive matches, no `_ =>`
pub fn request_cap(req: &Request) -> Option<&McpCap>;  // also exhaustive
pub mod later { pub const ALL: &[&str] = &[ /* every Later id */ ]; }
```

The map (AN1 state; AN3 moves `Later*` rows into the catalogue one feature at a time):

| Variant | Exposure |
|---|---|
| `Ping`, `Status`, `Publish`, `Subscribe`, `Unsubscribe`, `Browser::Subscribe/Unsubscribe` | NotForAgents(Transport) "IPC plumbing" |
| `ListProjects` | Resource(`projects`) |
| `ListSessions` | Resource(`sessions`) |
| `CreateSession` | Action(`session.create`) |
| `OpenProject`, `UpdateSession`, `DeleteSession`, `StartTurn`, `InterruptTurn`, `Rewind` | LaterAction(`project.open`, `session.update`, `session.delete`, `session.send`, `session.interrupt`, `session.rewind`) |
| `Engines`, `ReadAgentOptions` | LaterResource(`engines`, `engine.options`) |
| `SetModelUpdates`, `Index::SetAuto`, `Browser::Admin::SetEnabled` | NotForAgents(Admin) "network or permission switch; people only" |
| `AddAgent`, `RemoveAgent`, `Shutdown` | NotForAgents(Admin) |
| `Repo::Blob/Status/Diff/Branches` | LaterResource(`repo.blob`, `repo.status`, `repo.diff`, `repo.branches`) |
| `Repo::Stage{StageFile, StageHunk}` / `{UnstageFile, UnstageHunk}` / `{DiscardFile, DiscardHunk}` | LaterAction(`repo.stage` / `repo.unstage` / `repo.discard`) |
| `Repo::Commit/CreateBranch/SwitchBranch` | LaterAction(`repo.commit`, `repo.branch.create`, `repo.branch.switch`) |
| `Index::Status`, `Index::Refresh` | LaterResource(`index.status`), LaterAction(`index.refresh`) |
| `Index::InstallPlan/Install` | NotForAgents(Install) "downloads happen only when a person asks (rule 3)" |
| `Index::Explore` | NativeTool(`codegraph_explore`) |
| `Heads::Create/Wait/Send/List/Interrupt/Close/Merge` | NativeTool(`subagent_*`) |
| `Heads::Diff` / `Heads::Open` | LaterResource(`head.diff`) / NotForAgents(Desktop) "opens the OS file manager" |
| `Term::Open/Close/Input`, `Term::List/Snapshot/State` | LaterAction(`terminal.open/close/input`), LaterResource(`terminals`, `terminal.output`, `terminal`) |
| `Term::Resize/Subscribe` | NotForAgents(LiveStream) |
| `Browser::AgentCall{call}` | NativeTool(`browser::describe(call).0`) |
| `Browser::View`, `Browser::Admin::CloseTab` | LaterResource(`browser.tabs`), LaterAction(`browser.tab.close`) |
| `Browser::Control/Steer` | NotForAgents(PeopleOnly) "the user's controls over agents" |
| `Browser::Input` | NotForAgents(LiveStream) |
| `Browser::Navigate/History/SetDevice/OpenUserTab` | NotForAgents(UserTabs) "agents use their own tab through browser_*" |
| `Browser::HostViews/ViewFailed/Still` | NotForAgents(WindowHost) |
| `Act`, `Read`, `Wait` (AN1), `Ui` (AN2) | Door |
| `UiHost`, `UiAnswer` (AN2) | NotForAgents(WindowHost) |

### 1.3 Wire (`crates/forge-core/src/ipc.rs`)

AN1, `PROTOCOL_VERSION = 15`:

```rust
Request::Act  { cap: Option<McpCap>, action: String, input: serde_json::Value }
Request::Read { cap: Option<McpCap>, resource: String, params: serde_json::Value }
Request::Wait { cap: Option<McpCap>, topics: Vec<String>, session: Option<SessionId>, budget_s: u32 }
Reply::Act    { result: Result<ActOutcome, SurfaceError> }
Reply::Read   { result: Result<ReadOutcome, SurfaceError> }
Reply::Waited { result: Result<WaitOutcome, SurfaceError> }
```

AN2, `PROTOCOL_VERSION = 16`:

```rust
Request::Ui       { cap: Option<McpCap>, request: UiRequest }
Request::UiHost                                                   // this connection hosts the window driver
Request::UiAnswer { call: u64, result: Result<UiReply, UiError> }
Reply::Ui         { result: Result<UiReply, UiError> }
Reply::UiHosting  { sub: SubId }
Reply::UiAnswered
ServerMsg::UiCall { sub: SubId, call: u64, request: UiCall }
```

### 1.4 `McpScope` (`crates/forge-core/src/hydra.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAccess { None, Read, Drive }

pub struct McpScope { heads: bool, build: bool, browser: BrowserAccess, ui: UiAccess }
impl McpScope {
    pub const fn index_only() -> Self;            // unchanged meaning: build false, ui None
    pub const fn heads_and_index() -> Self;
    pub const fn with_browser(self, b: BrowserAccess) -> Self;
    pub const fn with_build(self, on: bool) -> Self;
    pub const fn with_ui(self, ui: UiAccess) -> Self;
    pub fn allows_build(self) -> bool;
    pub fn ui_access(self) -> UiAccess;
    pub fn tool_names(self) -> Vec<&'static str>;  // heads, codegraph_explore, ENTRY_TOOLS (AN1 slice A3), browser, UiAccess::tool_names
    pub fn as_tool_groups(self) -> String;         // canonical order heads,index,build,browser_*,ui_*
    pub fn from_tool_groups(raw: &str) -> Option<Self>;
}
impl UiAccess { pub fn tool_names(self) -> Vec<&'static str>; }
pub const ENTRY_TOOLS: [&str; 5] = ["forge_find", "forge_read", "forge_do", "forge_wait", "forge_batch"];
```

`turns.rs` sets `with_build(start.mode == AgentMode::Build)` and (AN2) `with_ui(...)` from the project key.

### 1.5 `forge-core::ui_drive` (AN2, new file `crates/forge-core/src/ui_drive.rs`)

```rust
pub struct UiRef(String);        // "n" + 1..8 digits; TryFrom<String>, serde as string
pub struct UiAgentId(String);    // [a-z][a-z0-9_.-]{0,47}(:[A-Za-z0-9_-]{1,32})?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiRegion { TitleBar, Sessions, Transcript, Composer, Heads, StatusBar, Ide, Explorer, Editor, BottomPanel, Browser, Dialog }
pub enum UiTarget { Ref(UiRef), Id(UiAgentId), Region(UiRegion) }   // parsed from one string: n12 | title_bar | session.row:42
pub enum UiCondition { Exists(UiTarget), Gone(UiTarget), Enabled(UiTarget), Disabled(UiTarget), Focused(UiTarget), Selected(UiTarget), TextVisible(String) }
pub struct UiMods { pub ctrl: bool, pub shift: bool, pub alt: bool, pub command: bool }
pub enum UiRequest {
    Snapshot { root: Option<UiTarget>, depth: Option<u8>, interactive_only: bool },
    Click { target: UiTarget, double: bool, secondary: bool },
    Type { target: Option<UiTarget>, text: String, submit: bool },   // text ≤ 4096
    Key { key: String, mods: UiMods },                                // egui::Key::from_name checked in forge-ui
    Scroll { target: Option<UiTarget>, lines: i16 },
    WaitFor { condition: UiCondition, timeout_s: u8 },
    Assert { condition: UiCondition },
    Screenshot { region: Option<UiTarget> },
}
pub struct UiCall { pub project: Option<ProjectId>, pub request: UiRequest }
pub enum Hit { Target, Other { wanted: String, got: String }, Nothing { wanted: String }, Dragged { wanted: String, by: String } }
pub struct ActReport {
    pub hit: Hit, pub focus: Option<String>, pub changes: Vec<String>, pub more_changes: u32,
    pub notices: Vec<String>, pub declared: Option<String>, pub ran: Vec<String>,
    pub settled: bool, pub settled_ms: u32,
}
pub enum UiReply {
    Snapshot { text: String, generation: u64 },
    Acted(ActReport),
    Waited { met: bool, observed: String },
    Asserted { passed: bool, actual: String },
    Shot { png: Vec<u8> /* base64 on the wire, like BrowserReply::Shot */, width: u32, height: u32 },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "ui_error", content = "detail", rename_all = "snake_case")]
pub enum UiError {
    NoWindow, OtherProject { window: Option<ProjectId> }, StaleRef { reference: String },
    NotFound { target: String, near: Vec<String> }, Protected { what: String },
    Disabled { what: String, reason: Option<String> }, CoveredByWebView { what: String },
    NotVisible, TakenOver, Busy, NotAllowed(String), Timeout { waited_ms: u32 },
    Unavailable(String), Bad(String),
}
impl UiError { pub fn to_text(&self) -> String; }
pub fn ui_allows(access: UiAccess, req: &UiRequest) -> bool;   // read: Snapshot, WaitFor, Assert, Screenshot
pub fn describe(req: &UiRequest) -> (&'static str, String);   // (tool name, one-line step text)
```

---

## 2. AN1 detail

### 2.1 Daemon dispatch (`crates/forge-daemon/src/surface_wire.rs`)

```rust
pub(crate) enum Caller { User, Agent { session: SessionId, project: ProjectId, scope: McpScope } }
pub(crate) async fn caller(shared: &Shared, cap: Option<&McpCap>) -> Result<Caller, SurfaceError>;
pub(crate) fn authorize(caller: &Caller, class: Class, scope: Scope, target: Option<ProjectId>) -> Result<ProjectId?, SurfaceError>;
pub(crate) async fn act(shared, connection, cap, action, input) -> Reply;     // Reply::Act
pub(crate) async fn read(shared, connection, cap, resource, params) -> Reply; // Reply::Read
pub(crate) async fn wait(shared, cap, topics, session, budget_s) -> Reply;    // Reply::Waited
```

Flow for `Act`: resolve caller → `catalogue().action(id)` (unknown → nearest ids) → `spec.input.validate` (bad → schema signature + `spec.example`) → authorize → `(spec.bind)(input, &BindCtx{project})` → `Box::pin(handle_request(shared, connection, typed)).await` (recursion needs the box; `handle_request` becomes `pub(crate)`) → `IpcError` mapped to `SurfaceError` → `(spec.render)(reply, &RenderCtx{now, rev: hub last seq, only_project})`. A bind function never produces `Act`/`Read`/`Wait`/`Ui` or a subscribing request.

Authorization (agents; the user actor may do everything except call with a missing `project`):

| Class | Agent rule | Refusal text |
|---|---|---|
| read, own project | allowed | — |
| read/write, other project | refused | `needs_grant`: "the workspace grant is not set up yet; ask the user" |
| write | `scope.allows_build()` | `not_allowed`: "Plan and Ask turns only read; ask the user to switch to Build" |
| external, destructive | refused in AN1 | `needs_approval`: "approvals are not built yet; ask the user to do it" |
| admin | refused | `not_allowed`: "only people can do this" |

Project-scoped inputs accept an optional `project` integer. Agents: absent → own; different → `needs_grant`. User: required. The `projects` resource renders only the agent's own project with "1 of N shown; others need the workspace grant" (owner question 2).

`McpCaps` gains `pub fn session(&self, cap: &McpCap) -> Option<(SessionId, McpScope)>`.

`wait`: subscribe to the hub after the current last seq, keep events whose `kind` matches a requested `EventSpec.hub_kind` and whose session belongs to the caller's project (session → project cached per call), optional `session` filter; return up to 20 rendered lines when the first arrives (plus anything else already queued), or `timed_out` at `min(budget_s, 55)`. The client uses `request_with_timeout(budget + 10 s)` like `heads`.

### 2.2 Text formats (compact, token-light)

`forge_find("session")`:
```
3 matches
read  sessions(limit?: 1..100, after?: int, project?: int) → rows   sessions in this project, newest first
do    session.create(project?: int) → session id   [write]   start an empty session in this project
wait  session.turn.ended(session?: int)   a turn in this project ended
```
In a Plan/Ask turn the write line ends `[write · needs Build]`. `forge_find()` with no query lists everything, grouped by feature, ≤ 40 lines then `N more; add a word`.

`forge_read("sessions")`:
```
sessions · project 3 "Forge" · 14 total · rev 9812
#42 idle "Fix terminal focus" claude opus · 2m
#41 running "Browser tabs" codex · 1h
… more: forge_read("sessions", {"after": 33})
```
Default limit 20; text cap 3,200 bytes (~800 tokens); titles cut at 60 chars; ages from `RenderCtx.now_ms` so snapshots are stable. `{"format": "json"}` returns `data` instead of `text`.

`forge_do("session.create", {})`:
```
created session #43 in project 3 (idle, claude default)
```

`forge_wait(["session.turn.ended"], 30)`:
```
session #43 turn 1 ended · completed · 12.3k in / 1.1k out
```
or `no events in 30 s; call forge_wait again`.

`forge_batch([{read:"sessions"},{do:"session.create"},{read:"sessions",params:{limit:1}}])`:
```
[1] sessions · project 3 … 
[2] created session #43 …
[3] sessions · project 3 · 15 total · rev 9820 …
```
On the first error: `[2] error … (step 3 not run)`; `isError` true.

Errors (all codes, one format):
```
error bad_input · session.create: unknown field "titel"
valid: project?: int
example: forge_do("session.create", {})
```
```
error unknown_action · "sesion.create"
did you mean: session.create, session.send
next: forge_find("session")
```

### 2.3 The five entry tools (`crates/forge-mcp/src/entry_tools.rs`)

| Tool | inputSchema | Description (≤ 25 words) | Runs in |
|---|---|---|---|
| `forge_find` | `{query?: string≤80, feature?: string≤32}` | "List Forge actions, resources and events matching a word. Each line is enough to call it." | mcp-serve, local catalogue + scope |
| `forge_read` | `{resource: string≤64, params?: object}` | "Read Forge state (sessions, projects…) as compact lines with ids and a revision." | daemon `Read` |
| `forge_do` | `{action: string≤64, input?: object}` | "Run a Forge action by id. Wrong input returns the schema and a working example." | daemon `Act` |
| `forge_wait` | `{topics: string[]≤8, session?: integer, budget_s?: 1..55}` | "Wait until a Forge event happens, up to budget_s. Costs nothing while waiting." | daemon `Wait` |
| `forge_batch` | `{steps: [{read?, params?, do?, input?}] ≤ 10}` | "Run several reads and actions in one call; stops at the first error." | mcp-serve loop over `read`/`act` |

`ToolBackend` gains (default bodies return "not available on this backend", so the test fake keeps compiling):

```rust
fn act<'a>(&'a self, action: String, input: Value) -> BoxFuture<'a, Result<Result<ActOutcome, SurfaceError>, ToolError>>;
fn read<'a>(&'a self, resource: String, params: Value) -> BoxFuture<'a, Result<Result<ReadOutcome, SurfaceError>, ToolError>>;
fn wait<'a>(&'a self, topics: Vec<String>, session: Option<SessionId>, budget_s: u32) -> BoxFuture<'a, Result<Result<WaitOutcome, SurfaceError>, ToolError>>;
```

### 2.4 Primer

Built by `forge_core::surface::primer`, prefixed by `turns.rs` **only when `mcp` is `Some`**, outermost (before the mode prefix), right before `TurnRequest` is built. Example (≈ 110 tokens):

```
[forge] project "Forge" #3 · session #42 · build · claude opus · context 41k (last turn)
Forge tools: forge_find("word") lists what you can read and do here; forge_read(resource), forge_do(action, input), forge_wait(topics, budget_s), forge_batch(steps). Ids are integers. Errors say how to fix the call.
```

`context` comes from the last `TurnRow.input_tokens` when known, else omitted. The same text goes to claude (positional prompt), codex (stdin) and ACP (`session/prompt`) because all three take `TurnRequest.prompt`; `--append-system-prompt` was rejected (Claude-only).

### 2.5 Tool-list budget test

`crates/forge-mcp/tests/budget.rs`: for each turn kind build `tools/list` through the fake backend (pair roles present) and assert `json.len().div_ceil(4) <= 3000`, printing every size:

| Turn kind | Scope |
|---|---|
| Ask/Plan | `index,browser_readonly` |
| Build | `index,build,browser_full` |
| Pair-lead Build | `heads,index,build,browser_full` |
| Pair-lead Build in the Forge project (AN2 row) | `heads,index,build,browser_full,ui_drive` |

Estimate today: about 2,050 tokens for pair-lead Build with entry tools, about 2,550 with `ui_drive`. If a row fails, shorten descriptions first; the fallback is listing only `forge_ui_snapshot` and `forge_ui_click` natively and reaching the rest through `forge_do("ui.*")`.

---

## 3. AN2 detail

### 3.1 Agent-ID helper for forge-ui widgets (`crates/forge-ui/src/drive/mark.rs`)

```rust
pub enum ControlRole { Button, Tab, Switch, Row, MenuItem, TextInput, Checkbox, Link }
pub struct AgentControl<'a> { /* id, role, label, enabled, reason, selected, action, protected */ }
impl<'a> AgentControl<'a> {
    pub fn button(id: impl Into<Cow<'a, str>>, label: impl Into<Cow<'a, str>>) -> Self;
    pub fn tab(..) -> Self; pub fn switch(..) -> Self; pub fn row(..) -> Self;
    pub fn menu_item(..) -> Self; pub fn text_input(..) -> Self;
    pub fn enabled(self, on: bool, reason_when_off: &'a str) -> Self;
    pub fn disabled(self, reason: &'a str) -> Self;
    pub fn selected(self, on: bool) -> Self;
    pub fn action(self, catalogue_id: &'static str) -> Self;   // what a click runs, e.g. "session.create"
    pub fn protected(self) -> Self;                             // approvals, grants, Vault, window close…
    pub fn attach(self, ui: &Ui, response: &Response);
}
pub fn agent_region(ui: &Ui, region: UiRegion);
pub fn agent_list(ui: &Ui, id: egui::Id, total: usize, first: usize, last: usize); // "14 rows, showing 1–9"
pub fn view_only(ui: &Ui, response: &Response, label: &str);                         // collapse, scroll, drag area
pub struct DriveContext { pub project: Option<ProjectId>, pub title: String, pub web_views: Vec<(String, egui::Rect)> }
```

`attach` calls `response.widget_info(|| WidgetInfo::{labeled|selected}(…))`, then `ctx.accesskit_node_builder(response.id, |n| { n.set_author_id(id); n.set_role(role); if disabled { n.set_disabled(); n.set_description(reason) } })`, and records `{action, protected}` for `response.id.value()` in a per-pass side table in egui temp memory (cleared when the pass number changes). Painted-only controls (the title-bar search box) get `ui.interact(rect, id, Sense::hover())` first so they exist in the tree. It is cheap when accesskit is off: `accesskit_node_builder` returns `None` and the side table write is skipped.

Agent IDs for AN2 (dots for structure, `:<id>` for rows):

| Area | IDs |
|---|---|
| Title bar | `title.app.code/seo/automations` (switch; SEO "arrives in M11", Automations "arrives in M12"), `title.project`, `title.branch`, `title.mode.agentic/ide`, `title.search` (disabled "arrives in S5"), `title.agents`, `title.browser`, `title.browser.agent`, `title.browser.mine`, `title.layout.left/bottom/right`, `title.dev`, `title.settings` (disabled "arrives in M8"), `title.window.min/max/close` (protected), drag area `view_only` |
| Sessions | region `sessions`, `sessions.filter`, `sessions.new` (action `session.create`), `session.row:<id>`, `session.menu:<id>`, `session.rename:<id>`, list counts via `agent_list` |
| Composer | region `composer`, `composer.input`, `composer.send` (action `session.send`), `composer.stop` (`session.interrupt`), `composer.stop_all`, `composer.mode.<build/plan/ask>`, `composer.agent`, `composer.attach`, `composer.approve` (protected) |

### 3.2 Snapshot format and limits (`drive/snapshot.rs`)

```
window "Forge — Forge" 1440×900 · gen 7
  title_bar
    switch "Code" selected                         [title.app.code]
    switch "SEO" disabled: "arrives in M11"        [title.app.seo]
    button "Search (Ctrl+K)" disabled: "arrives in S5"   [title.search]
    button "Agent browser"                         [title.browser]
  sessions (14 rows, showing 1–9)
    row "Fix terminal focus" selected              [session.row:42]
    button "⋯"                                     [n12]
  composer
    text_input "Describe the change… @ file" focused   [composer.input]
    button "Send"                                  [composer.send]
  web view: browser tab 3 → use browser_snapshot
```

- One node per line: role (short lowercase name), quoted label (≤ 60 chars), `= value`, states (`disabled: "reason"`, `checked`, `selected`, `focused`, `protected`), then `[agent id]` or `[nK]`.
- Plain `GenericContainer` nodes are folded away unless they carry a region or agent ID; text nodes are skipped when `interactive_only`.
- Arguments: `root` (target), `depth` (default 12), `interactive_only` (default false). Default cap 6,000 bytes (~1,500 tokens), then `… 37 more nodes; narrow with root=<region|id> or depth`.
- Native web views come from `DriveContext.web_views` (they are not in egui's tree).

### 3.3 Refs and staleness (`drive/refs.rs`)

Every snapshot bumps `generation` and mints `n1…nK` for nodes without an agent ID, mapping each to `(node u64, role, label)`. A ref from an older generation, or whose node is gone or changed role or label, answers `StaleRef` ("take a fresh snapshot"). Agent IDs never go stale; a missing one is `NotFound` with up to three nearest IDs.

### 3.4 Actions and confirmation (`drive/driver.rs`, `drive/act.rs`)

```rust
pub struct UiDriver { /* one job at a time */ }
impl UiDriver {
    pub fn new() -> Self;
    pub fn submit(&mut self, call: u64, request: UiCall) -> Result<(), UiError>;    // Busy when a job runs
    pub fn before_pass(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput);
    pub fn after_pass(&mut self, ctx: &egui::Context, out: &mut egui::FullOutput, dctx: &DriveContext)
        -> Option<(u64, Result<UiReply, UiError>)>;
}
```

Job steps (deadlines measured in `RawInput.time`, so headless tests need no sleeps):
1. **Prepare:** `ctx.enable_accesskit()`, request a repaint, wait one pass for a fresh tree. If `request.project` is set and differs from `DriveContext.project` → `OtherProject`.
2. **Resolve:** target → node → bounds centre (points). Refuse before any input when: the node or an ancestor is protected, or the point lies inside any protected node's bounds (`Protected`); the node is disabled (`Disabled{reason}`, nothing clicked); the point is inside a native web view rect (`CoveredByWebView`).
3. **Input:** pass A `PointerMoved(centre)`, pass B press, pass C release (two presses for `double`). `Type`: click the target (if given), then `Event::Text`, then Enter press/release when `submit`. `Key`: refused if the focused node is protected. `Scroll`: `MouseWheel` at the target centre. Real user pointer presses, keys, text or wheel events in `raw` during a job end it with `TakenOver`; real `PointerMoved` events are dropped so the synthetic pointer holds.
4. **Hit check** (after pass C): `interaction_snapshot.clicked` vs the target id → `Hit::Target`, `Hit::Other{got}` (label + agent ID or ref of what egui hit), `Hit::Nothing`; `drag_started` on another widget → `Hit::Dragged{by}`.
5. **Settle:** keep passes coming (`request_repaint_after(16 ms)`) until two consecutive trees render identically **and** at least 150 ms of `time` passed, capped at 2 s → `settled: false`.
6. **Report:** tree diff (`+`, `-`, `~` lines, max 12, `more_changes`), focus (from `TreeUpdate.focus`), notices (new `Alert`/`Status` nodes or IDs starting `notice.`), `declared` action from the side table. The daemon fills `ran`.
7. `output_hook` side: while a job runs, drop `StartDrag`, `Close`, `Minimized`, `Maximized`, `Fullscreen` viewport commands; set `raw.focused = true`.

`WaitFor`/`Assert` evaluate `UiCondition` on each new tree (WaitFor until `timeout_s`, max 55). `Screenshot` sends `ViewportCommand::Screenshot` and crops the `Event::Screenshot` image to the region (real window only; headless answers `Unavailable("screenshots need the Forge window; use forge_ui_snapshot")`). PNG encoding happens in forge-app, which already has the `image` crate.

Text of an action answer (`crates/forge-mcp/src/ui_tools.rs`):
```
click [title.browser.mine] → hit [n41] "title bar drag area", not the target
focus: none
changes: none
ran: none (declared: none)
settled in 180 ms
```

### 3.5 Headless (`drive/headless.rs`)

```rust
pub struct HeadlessWindow { /* ctx, shell, driver, size, time */ }
impl HeadlessWindow {
    pub fn new(shell: Shell, size: egui::Vec2) -> Self;
    pub fn sample() -> Self;                                  // Shell::new_sample, 1440×900
    pub fn shell_mut(&mut self) -> &mut Shell;
    pub fn frame(&mut self, events: Vec<egui::Event>);
    pub fn call(&mut self, request: UiCall) -> Result<UiReply, UiError>;   // passes until answered, ≤ 600 passes
}
```

The real window and tests share `UiDriver`; only the event source differs (`raw_input_hook`/`output_hook` vs the loop above). `Shell::drive_context(&self) -> DriveContext` supplies the open project and native web view rects.

### 3.6 Window ↔ daemon route

```
forge_ui_* (mcp-serve) → Request::Ui{cap} → daemon ui_wire: scope.ui_access() + ui_allows → UiCall{project: cap's project}
  → ServerMsg::UiCall to the hosting window (none: NoWindow "Open Forge to use forge_ui tools")
  → forge-app ui_link thread → UiInbox + ctx.request_repaint() → raw_input_hook → UiDriver
  → output_hook answer → UiInbox → ui_link → Request::UiAnswer → daemon fills ActReport.ran → Reply::Ui
```

Daemon (`crates/forge-daemon/src/ui_wire.rs`):

```rust
pub struct UiHosts { /* live windows, pending calls */ }
impl UiHosts {
    pub fn attach(&self) -> mpsc::Receiver<(u64, UiCall)>;
    pub async fn call(&self, call: UiCall, deadline: Duration) -> Result<UiReply, UiError>;
    pub fn answer(&self, call: u64, result: Result<UiReply, UiError>);
    pub fn note_user_action(&self, id: &'static str);   // appended to every in-flight call's `ran`
}
```

Deadlines: `WaitFor` `timeout_s + 5` (≤ 55), others 15 s; on expiry `NotVisible` ("Forge did not answer; it may be minimised"). A late answer for an unknown call is dropped. `handle_one_request` calls `note_user_action` when `request_cap(&req).is_none()` and `exposure(&req)` is `Action`/`LaterAction`. Each agent call publishes a durable `ui.step` hub event (`session`, tool, step text, outcome; no typed text), which the future banner and the transcript can read.

Scope: `turns.rs` reads store key `ui.access:<project id>`; non-head turns only; Plan/Ask capped at `read`. Until Settings (M8) exist, how the owner sets the key is owner question 1.

### 3.7 Safety summary

- Local only, same per-turn cap; `ui: none | read | drive`, default `none`.
- Protected: `title.window.min/max/close`, `composer.approve`, and every future approval, grant, Vault, remote and security control (they must use `.protected()`; reviewer check).
- No OS-level input: events go into egui only, so other apps are never touched; real input from the person ends the job (`TakenOver`).
- **Canvas-gated, not in AN2:** the "agent is driving" banner with Take over and Stop (new UI; `design/canvases/` first). AN2 does not need it because `drive` is only possible in a project the owner switched on, and touching the mouse or keyboard already takes over. The `ui.step` events are the banner's data source when it is built.

---

## 4. Slices

Waves run in order; slices in one wave run in parallel (`isolation: worktree`). "Owns" = the only files the slice may edit; anything else needs the lead.

### Wave 1

**A1a — surface core types** · rust-implementer · normal · ~400 lines
- Creates `crates/forge-core/src/surface/{mod.rs, spec.rs, schema.rs, error.rs}`; edits `crates/forge-core/src/lib.rs` (`pub mod surface;`).
- Tests (unit, in the new files): `schema_subset_to_json_schema` (insta), `validate_rejects_unknown_field_and_lists_valid_ones`, `validate_checks_types_ranges_enums_required`, `check_subset_rejects_33_props_and_bad_names`, `signature_is_compact`, `surface_errors_render_as_teaching_text` (insta, every code), `surface_error_crosses_the_wire`, `nearest_suggests_close_ids`.
- Accept: `cargo nextest run -p forge-core` green; no catalogue entries yet.

**A1c — composable `McpScope`** · rust-implementer · normal · ~200 lines + snapshot updates
- Owns `crates/forge-core/src/hydra.rs` (McpScope, UiAccess, tool groups), `crates/forge-engines/src/backend.rs` (`as_tool_groups()` now `String`), `crates/forge-engines/tests/registry.rs` + `crates/forge-engines/tests/snapshots/*.snap`, `crates/forge-daemon/src/turns.rs` (only the scope line: `.with_build(...)`), `crates/forge-app/src/mcp_serve.rs` (only `parse_tool_groups` if needed).
- Tests: `tool_groups_parse_in_any_order_and_round_trip`, `tool_groups_reject_unknown_duplicate_or_missing_index`, `legacy_tool_group_strings_still_parse`, `build_flag_follows_turn_mode` (forge-daemon `tests/turns.rs`, owned here for this one test); updated `claude_mcp_launch_allows_only_scoped_forge_tools` and snapshots.
- Accept: `-p forge-core -p forge-engines -p forge-daemon` touched tests green; ui tool names exist but no scope enables them yet.

### Wave 2

**A1b — catalogue, exposure map, wire 15** · rust-implementer · hard · ~550 lines
- Creates `crates/forge-core/src/surface/{catalogue.rs, exposure.rs, projects.rs, sessions.rs, primer.rs}`; edits `surface/mod.rs`, `crates/forge-core/src/ipc.rs` (Act/Read/Wait, replies, protocol 15, snapshot test inputs) and its `snapshots/*.snap`; edits `crates/forge-daemon/src/server.rs` **only** to add three stub arms answering `Unavailable` (so `main` compiles).
- Tests: `catalogue_ids_unique_and_well_formed`, `every_action_example_validates_against_its_schema`, `every_schema_is_inside_the_subset`, `later_entries_only_shrink` (`later::ALL.len() <= 29`, the unique `Later*` ids of §1.2), `exposure_names_only_catalogue_ids` (spot checks per row of §1.2), `session_create_binds_to_create_session_with_caller_project`, `sessions_render_compact_rows` (insta, fixed `now_ms`), `projects_render_own_project_with_grant_note` (insta), `turn_ended_event_renders_ids_and_counts_only`, `primer_fits_700_bytes_and_names_the_five_tools` (insta), updated `client_messages_snapshot` / `server_messages_snapshot`.
- Accept: `-p forge-core` green; `-p forge-daemon` builds; adding a `Request` variant without an `exposure` arm fails to compile (shown once in the slice report by a scratch edit, then reverted).

### Wave 3

**A2a — daemon `Act`/`Read`/`Wait`** · rust-implementer · hard · ~350 lines + tests
- Creates `crates/forge-daemon/src/surface_wire.rs`, `crates/forge-daemon/tests/surface.rs`; edits `server.rs` (replace stubs, `handle_request` → `pub(crate)`), `lib.rs` (mod line), `client.rs` (`act`, `read`, `wait` with budget timeout), `hydra_wire.rs` (`McpCaps::session`).
- Tests: `read_sessions_lists_the_same_rows_as_list_sessions` (P2), `act_session_create_reaches_the_typed_handler` (row in `ListSessions`, same `session.updated`/project event as the typed path), `agent_cannot_touch_another_project_without_grant`, `plan_turn_cap_cannot_write`, `unknown_action_and_bad_input_errors` (insta), `user_actor_act_needs_project`, `wait_returns_own_project_turn_end_and_times_out`, `wait_budget_is_capped_at_55`.
- Accept: `-p forge-daemon` touched tests green.

**A2b — primer injection** · rust-implementer · trivial · ~40 lines
- Owns `crates/forge-daemon/src/turns.rs` (prefix block only) and a new `crates/forge-daemon/tests/primer.rs`.
- Tests: `primer_prefixed_once_when_mcp_attached`, `no_primer_without_mcp`, `transcript_prompt_excludes_primer` (TurnStarted payload).
- Accept: green; the captured `TurnRequest.prompt` starts with `[forge] project`.

**A3 — five entry tools + budget** · rust-implementer · normal · ~400 lines
- Creates `crates/forge-mcp/src/entry_tools.rs`, `crates/forge-mcp/tests/entry.rs`, `crates/forge-mcp/tests/budget.rs`; edits `forge-mcp/src/{rpc.rs, tools.rs, lib.rs}`, `crates/forge-mcp/tests/mcp.rs` (expected lists), `crates/forge-core/src/hydra.rs` (`ENTRY_TOOLS` in `tool_names`), `crates/forge-engines/tests/registry.rs` + snapshots (allowed lists gain the five names).
- Tests: `tools_list_always_has_the_five_entry_tools`, `forge_find_lines` (insta), `forge_find_marks_writes_needing_build`, `forge_do_bad_input_shows_schema_and_example`, `forge_batch_stops_at_first_error`, `forge_batch_rejects_more_than_10_steps`, `forge_wait_clamps_budget`, `tools_list_fits_the_token_budget_for_every_turn_kind`.
- Accept: `-p forge-mcp -p forge-engines -p forge-core` touched tests green; budget printed in the slice report.

### Wave 4

**A4 — AN1 end to end** · test-engineer (with rust edits) · normal · ~250 lines
- Owns `crates/forge-app/src/mcp_serve.rs` (`DaemonBackend::{act, read, wait}`), creates `crates/forge-app/tests/surface_e2e.rs`.
- Test `scripted_agent_lists_catalogue_reads_sessions_and_creates_one`: in-process daemon with a recording fake `TurnDriver` that holds the turn open (so the cap stays live); `OpenProject` → `CreateSession` → `StartTurn` (Build); take `McpAttach` from the recorded request; spawn the real `forge mcp-serve` with that cap and `as_tool_groups()`; script JSON-RPC: `tools/list` (five entry tools), `forge_find`, `forge_read sessions` (1 row), `forge_do session.create`, `forge_read sessions` (2 rows); assert the primer in the recorded prompt; interrupt the turn.
- Accept: **AN1 accept met**; fmt, clippy (touched crates) and touched tests green. Then docs-keeper writes D-rows and the ROADMAP evidence.

**B1 — ui wire types, protocol 16** · rust-implementer · normal · ~300 lines
- Creates `crates/forge-core/src/ui_drive.rs`; edits `forge-core/src/lib.rs`, `ipc.rs` (+ snapshots), `surface/exposure.rs` (three rows); stub arms in `crates/forge-daemon/src/server.rs` (`Ui` → `NoWindow`, `UiHost` → refuse, `UiAnswer` → ok) and `crates/forge-daemon/src/client.rs` (`read_loop` ignores `UiCall` for now).
- Tests: `ui_access_table`, `ui_target_parses_refs_regions_and_ids`, `ui_errors_render_as_teaching_text` (insta), `ui_messages_cross_the_wire`, updated IPC snapshots.
- Accept: workspace builds; `-p forge-core` green.

### Wave 5

**B2a — snapshot read path in forge-ui** · rust-implementer · hard · ~500 lines
- Creates `crates/forge-ui/src/drive/{mod.rs, tree.rs, snapshot.rs, refs.rs, mark.rs}`, `crates/forge-ui/tests/drive_snapshot.rs`; edits `forge-ui/src/lib.rs` (`pub mod drive;`) and `forge-ui/src/shell.rs` (**only** `pub fn drive_context(&self) -> DriveContext`).
- Tests (small test UIs, not the shell): `named_control_has_author_id_role_and_disabled_reason`, `unnamed_interactive_node_gets_a_short_ref`, `painted_only_control_appears_once_named`, `snapshot_respects_root_depth_interactive_only_and_byte_cap`, `agent_list_says_rows_showing`, `web_view_named_in_snapshot`, `stale_ref_after_new_generation_or_changed_label`, `snapshot_of_small_ui` (insta).
- Accept: `-p forge-ui` touched tests green; accesskit stays off unless enabled (test `accesskit_off_by_default`).

**B4a — daemon ui route** · rust-implementer · normal · ~300 lines
- Creates `crates/forge-daemon/src/ui_wire.rs`, `crates/forge-daemon/tests/ui.rs`; edits `server.rs` (arms, `PendingStream::Ui`, `note_user_action` hook), `lib.rs`, `client.rs` (`ui`, `ui_host`, `next_ui_call`, `ui_answer`, `UiCall` channel in `read_loop`), `turns.rs` (scope `ui` from `ui.access:<project>`).
- Tests (fake host = a second `Client`): `ui_call_without_window_answers_no_window`, `ui_call_round_trips_through_host`, `read_scope_cannot_drive`, `call_carries_the_caps_project`, `user_actions_during_a_call_fill_ran`, `host_disconnect_fails_pending_calls`, `late_answer_is_dropped`, `ui_access_from_project_key_heads_never`.
- Accept: `-p forge-daemon` touched tests green.

**B5 — `forge_ui_*` MCP tools** · rust-implementer · normal · ~300 lines
- Creates `crates/forge-mcp/src/ui_tools.rs`, `crates/forge-mcp/tests/ui_tools.rs`; edits `forge-mcp/src/{rpc.rs, tools.rs, lib.rs}`, `forge-mcp/tests/budget.rs` (ui row). `ToolBackend::ui(&self, UiRequest)` with a default body.
- Tests: `ui_tools_listed_by_access` (read: snapshot/wait_for/assert/screenshot; drive adds click/type/key/scroll), `ui_click_text_reports_hit_focus_changes_ran` (insta), `ui_errors_are_tool_errors_with_teaching_text`, budget row passes.
- Accept: `-p forge-mcp` green.

### Wave 6

**B2b — driver, actions, headless** · rust-implementer · hard · ~600 lines
- Creates `crates/forge-ui/src/drive/{driver.rs, act.rs, diff.rs, headless.rs}`, `crates/forge-ui/tests/drive_act.rs`; edits `drive/mod.rs`.
- Tests (HeadlessWindow over small test UIs and the sample shell): `click_by_agent_id_is_a_real_pointer_click`, `click_reports_the_node_that_was_hit`, `drag_area_under_a_control_is_reported`, `protected_control_refuses_click_type_and_key`, `disabled_control_reports_reason_without_clicking`, `click_inside_web_view_rect_is_refused`, `type_focuses_inserts_and_submits`, `report_has_diff_focus_and_notices_after_settle`, `real_input_during_job_ends_it_taken_over`, `window_commands_are_dropped_during_jobs`, `wait_for_and_assert`, `other_project_is_refused`, `screenshot_headless_is_unavailable`.
- Accept: `-p forge-ui` touched tests green.

**B3 — agent IDs on title bar, sessions, composer + ratchet** · ui-builder · normal · ~300 lines
- Owns `crates/forge-ui/src/{title_bar.rs, sessions.rs, composer/mod.rs, shell.rs}` (regions; `drive_context` already exists), creates `crates/forge-ui/tests/agent_ratchet.rs` and `crates/forge-ui/tests/agent_ratchet.json`.
- No visual change (rule: a bug-free look-preserving change needs no canvas); existing `behaviour.rs`/`ui.rs` tests must stay green.
- Tests: `title_bar_controls_have_agent_ids`, `disabled_controls_say_why`, `sessions_rows_and_counts_are_named`, `composer_controls_are_named`, `interactive_controls_without_agent_id_never_grow_per_screen` (screens: no project, Agentic sample, Agentic sample with browser pane, IDE sample; counts from `prev_pass.widgets` minus nodes with `author_id`; rewrites the JSON when a count falls, fails when one rises, like D144).
- Accept: `-p forge-ui` touched tests green; ratchet baseline committed.

### Wave 7

**B4b — window wiring** · rust-implementer · normal · ~300 lines
- Creates `crates/forge-app/src/ui_link.rs`, `crates/forge-app/tests/ui_e2e.rs`; edits `forge-app/src/main.rs` (`raw_input_hook`, `output_hook`, start the link, PNG encode for `Shot`), `forge-app/src/mcp_serve.rs` (`DaemonBackend::ui`), and `forge-app/src/cli.rs` only if the owner picks option 1a.
- Tests: `inbox_hands_calls_to_driver_and_answers_back` (unit), `scripted_agent_snapshots_and_clicks_a_headless_window_over_mcp` (in-process daemon; a host thread runs `HeadlessWindow::sample()` behind a real `Client` with `UiHost`; real `forge mcp-serve` child with a `ui_drive` cap; `forge_ui_snapshot`, `forge_ui_click title.layout.left`, answer shows `changes` and the sessions region gone).
- Accept: green; no window is opened by any test.

**B6 — AN2 acceptance** · test-engineer · normal · ~150 lines
- Creates `crates/forge-ui/tests/drive_acceptance.rs` (+ insta snapshots).
- Tests: `agent_lists_every_disabled_control_on_the_agentic_screen` (snapshot with `interactive_only`, filter `disabled:`; insta of the list), `my_tabs_click_is_reproduced_or_explained` (sample shell with the browser pane open; `Click title.browser.mine`; insta of the `ActReport`; the slice report states whether `hit` was `Target`, `Other` or `Dragged` and what that explains).
- Accept: **AN2 accept met** in headless tests; the owner's real-exe snapshot in the Forge project at the next checkpoint. Then docs-keeper: D-rows, ROADMAP evidence, ARCHITECTURE crate rows (`forge-core` surface, `forge-ui` drive).

### Parallelism at a glance

| Wave | Slices |
|---|---|
| 1 | A1a ∥ A1c |
| 2 | A1b |
| 3 | A2a ∥ A2b ∥ A3 |
| 4 | A4 ∥ B1 |
| 5 | B2a ∥ B4a ∥ B5 |
| 6 | B2b ∥ B3 |
| 7 | B4b ∥ B6 |

Shared files touched in more than one slice are always in different waves: `hydra.rs` (A1c, A3), `server.rs` (A1b, A2a, B1, B4a), `client.rs` (A2a, B1, B4a), `turns.rs` (A1c, A2b, B4a), `ipc.rs` (A1b, B1), `exposure.rs` (A1b, B1), `registry.rs` tests (A1c, A3), `shell.rs` (B2a, B3), `drive/mod.rs` (B2a, B2b), `mcp_serve.rs` (A1c, A4, B4b), `budget.rs` (A3, B5), `forge-mcp/src/{rpc,tools,lib}.rs` (A3, B5).

---

## 5. Risks

| Risk | Mitigation |
|---|---|
| eframe disables accesskit when a screen reader leaves | The driver re-enables it at the start of every job. |
| Window minimised or hidden: no passes, no hooks | Daemon deadline answers `NotVisible`; the job ends by `time` on the next pass and its late answer is dropped. |
| Synthetic press on the title bar starts a real OS drag or closes the window | `output_hook` drops window commands during jobs; window buttons are protected. |
| Custom widgets invisible to the tree | The helper creates the node; the ratchet counts unnamed interactive widgets from `WidgetRects`, not from the tree. |
| egui-internal widgets (scroll bars, resize handles) can't be named | They sit in the ratchet baseline; only growth fails. |
| Virtualised lists show only visible rows | `agent_list` says "14 rows, showing 1–9"; data comes from `forge_read`. |
| Injected events reach egui widgets under a native web view a person couldn't click | `CoveredByWebView` refusal. |
| `tools/list` near the 3,000-token budget | Measured per turn kind; fallback in §2.5. |
| Primer adds ~110–150 tokens to every turn's context | Only on MCP turns; owner question 4. |
| Recursive `handle_request` from `Act` | `Box::pin`; bind never returns a door request (test). |
| Comment ratchet forbids new comments | Called out above; reviewers reject doc comments that restate names. |
| A shell-capable agent can reach the IPC token and call anything as the user | Pre-existing; unchanged by this plan; listed for the final security audit. |
| The parent plan is still marked "draft" in its header | The lead treats it as accepted; D156–D161 rows land with A4/B6. |

## 6. Alternatives rejected (one line each)

- One MCP tool per catalogue action — the tool list grows with features (P6).
- A separate handler per encoding — two paths drift; `bind` → typed `Request` → one `handle_request`.
- Wildcard-free check by a test that constructs every variant — can't enumerate variants; the exhaustive match plus the clippy deny is a compile error.
- `jsonschema` crate — the D152 subset is small; our validator gives teaching errors.
- Owned/`Cow` schemas now — only M8.5 plugins need them; added then.
- `--append-system-prompt` for the primer — Claude-only.
- Keeping accesskit always on — per-pass cost while idle.
- Reading the tree through the OS accessibility API (UIA / AX) — platform code twice and a screen-reader activation dance; egui already hands us the tree.
- OS-level synthetic input (SendInput / CGEvent) — moves the user's real cursor and can hit other apps.
- Driving a second real exe for tests — owner decision 6 of the parent plan says headless only.
- Catalogue action IDs as accesskit `class_name` — misuses a platform field read by screen readers; a side table is private.
- Inferring "which action ran" from the clicked control alone — reports intent, not effect; the daemon sees the real request.

## 7. Open questions for the owner

1. **Turning `drive` on for G:\Forge before Settings (M8):** (a) a CLI `forge ui-access off|read|drive --project <root>` (an agent's shell could run it too, like any IPC call today), (b) an environment variable read when the daemon starts, or (c) wait for the Settings page. Recommended: (a).
2. **`projects` without a workspace grant:** only the agent's own project with "1 of N shown" (recommended), or all project names.
3. **`ui: read` default:** off unless the project switch is on (recommended; saves ~500 tokens per turn), or read for every turn.
4. **Primer on every MCP turn**, including resumed ones (~110–150 tokens each): accept?
5. **Until the banner canvas is approved**, is "drive only where you switched it on, and any touch of mouse or keyboard takes over" acceptable?
6. **Window minimise/maximise/close are protected for agents** (recommended): agree?

### Answers

- **Question 1 (owner, 2026-12-05): none of (a)–(c). "Use a flag that exists only in development builds."** `drive` can be switched on only in a build compiled with a Cargo feature that is off by default and never in release packaging. No CLI command, IPC call or file turns it on in a normal build. B4b builds this instead of the CLI.
- **Questions 2–6:** the lead built on the recommended answers and told the owner on 2026-12-04; the owner has not confirmed them explicitly.
