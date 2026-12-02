# M3 — Agentic mode UI: plan

Canvas: `design/canvases/Main.dc.html` (approved). Spec: `specs/001-m3-agentic-mode-ui/spec.md`. Tokens: `design/tokens.css`, `DESIGN.md`. Decisions below are proposed as D63–D70.

## 0. Constraints that shape the design
- The daemon owns turns (ARCHITECTURE: closing the window must not kill agents). D57: turns over IPC come now. The UI today holds no `Client`: `daemon_link.rs` keeps it inside the link thread and exposes only `LinkStatus`.
- `forge-daemon` depends on core/paths/store only; `forge-git` is an empty shell; `forge-ui` depends on egui only.
- Plan and Ask are both read-only. `TurnMode` has only `ReadOnly`/`Build` (D61). The model argument from the UI reaches argv unguarded today (`registry.rs` has no leading-dash check); fix in S1.
- Nothing on C:; spawn only through `ProcessFence`/`forge_paths::os` (git too); no console window; Windows + macOS twins for all new FFI.

## 1. Candidates (engine side: who owns a turn)
| | A. Turn service in the daemon (recommended) | B. Session actors in a new `forge-agent` crate | C. UI owns turns |
|---|---|---|---|
| State | `TurnService` in `forge-daemon`: one map `SessionId → RunningTurn`; one task per turn | one tokio actor per session with a mailbox and its own state machine | UI thread/process |
| Public surface | 9 IPC requests; transcript = projection of the event log | same IPC plus a command enum and a crate boundary | none |
| Verdict | deepest: one module hides spawn, coalesce, publish, checkpoint, busy guard | queueing/approval states M3 does not need (Send is disabled while running); extra crate for the same behaviour | breaks "agents outlive the window" |

Screened against `design-red-flags.md`: no pass-through layer in A (the service completes the operation); one owner per state (store rows are written only by `TurnService`; the UI reads events); the `turns` table is a projection of `turn.*` events and never read by the UI. The only hand-synced list is tokens (Rust/CSS/docs): a test makes the build fail when they disagree (S3). Principles applied: boundary-discipline (validate model/effort/paths at the IPC edge, trust types inside), model-the-domain (`AgentMode`, `SessionStatus`, `BlockKind` instead of flags), separate-before-serializing-shared-state (one session = one running turn, enforced by the map; no locks across sessions), make-operations-idempotent (interrupt, rewind, checkpoint refs by `<session>/<n>`), subtract-before-you-add (no goal/pair/slash-command stubs).

## 2. Engine side

### 2.1 Types (`forge-core::agent`, new; wire types stay private to `forge-core::ipc`)
```rust
pub enum AgentMode { Build, Plan, Ask }                       // composer segment
pub struct TurnId(pub i64);                                   // rowid of `turns`
pub struct StartTurn { session: SessionId, prompt: String, mode: AgentMode, engine: EngineKind,
    model: Option<ModelId>, effort: Option<EffortLevel>, attachments: Vec<PathBuf>, approves_plan: Option<u32> }
pub enum SessionStatus { Idle, Running, PlanWaiting }         // sidebar dot: Running=ok, PlanWaiting=warn ("needs you"), Idle=muted; Review(purple) is M4
pub struct SessionRow { session: Session, status: SessionStatus, last_active_ms: UnixMs, checkpoint: Option<u32>, settings: SessionSettings }
pub struct SessionSettings { engine, model, effort, mode, ask_model: Option<ModelId>, idle_timeout_s: Option<u32> }
pub enum AgentEvent {                                         // kinds `turn.started|turn.ended|checkpoint.created|session.rewound|session.updated`
    TurnStarted { turn, n: u32, mode, engine, model, effort, prompt, attachments, approves_plan },
    TurnEnded { turn, end: TurnEnd, usage: TokenUsage },
    CheckpointCreated { n: u32, tracked: bool }, SessionRewound { to: u32, restored: u32 }, SessionUpdated(SessionRow) }
```
`ModelId` / `EffortLevel` are validated newtypes (non-empty, ≤ 128 chars, no leading `-`, no control chars) built only by `TryFrom<String>`; serde deserialization goes through it, so an invalid value cannot cross IPC.

### 2.2 IPC (protocol 2; `forge-core::ipc`, handled in `forge-daemon::server`)
`OpenProject{root}` → `Project{project, branch}` · `ListSessions{project}` → `Sessions` · `CreateSession{project}` → `SessionCreated` · `UpdateSession{session, patch}` (title, settings) · `DeleteSession{session}` (refs and rows; refused while running) · `Engines` → `Engines(Vec<EngineInfo>)` (detected CLIs, versions, capabilities, model choices) · `StartTurn(StartTurn)` → `TurnStarted{turn}` · `InterruptTurn{turn}` · `Rewind{session, checkpoint}` → `Rewound`. Turn output is not a reply: clients `Subscribe` to `session:<id>` (transcript) and `project:<id>` (sidebar rows via `session.updated`). Errors: new `IpcErrorCode`s `SessionBusy`, `NoSuchSession`, `NoEngine`, `BadInput`.
`PROTOCOL_VERSION` becomes 2. A stale daemon answers `BadProtocol`; the link then runs the existing stop path and respawns (risk R1).

### 2.3 `TurnService` (`forge-daemon/src/turns.rs`) — one module, one entry `start(StartTurn) -> TurnId`
1. Validate (session exists and is idle, engine detected, paths inside the project unless chosen by picker); resolve `ModePolicy` (below); read the last `resume_token` for `(session, engine)` from the store.
2. Take `busy.guard()` and move it into the turn task (D41: daemon never idle-exits under a turn).
3. Before turn 1: `Checkpointer::snapshot` → checkpoint 0. Insert the `turns` row, publish `turn.started`.
4. `backend.start_turn(req)`; forward each `EngineEvent` through a **delta coalescer** (merge adjacent `TextDelta`/`ThinkingDelta` for ≤ 100 ms or 8 KiB, flush before any other event) → `hub.publish(ev.to_new_event(session))` (D44). Persist `resume_token` when `SessionStarted` arrives.
5. On `Exited`: update the `turns` row, `snapshot` (checkpoint n), publish `turn.ended`, `checkpoint.created`, `session.updated`, then drop the guard. Idempotent: a snapshot for an existing ref is skipped.
6. `interrupt(turn)` = `TurnControl::interrupt` (idempotent, D47). Daemon `Shutdown` interrupts all turns first.

### 2.4 Modes (`forge-engines/src/modes.rs`, pure)
```rust
pub struct ModePolicy { pub turn_mode: TurnMode, pub model: Option<ModelId>, pub prompt_prefix: &'static str }
pub fn resolve(mode: AgentMode, engine: EngineKind, chosen: Option<ModelId>, ask_model: Option<ModelId>) -> ModePolicy;
```
Build → `TurnMode::Build`, chosen model. Plan → `ReadOnly`, chosen model, prefix "plan only: reply with a short numbered plan, change nothing". Ask → `ReadOnly`, `ask_model` or the engine's cheap default (claude `haiku`; codex/opencode/cursor: engine default, because no cheap model is known for them, D61 flags), prefix "answer the question, read only". No path in `resolve` can produce `Build` for Plan/Ask (type-level: the only `Build` arm is `AgentMode::Build`). Per-engine enforcement is the existing D61 argv (`--permission-mode plan`, `sandbox_mode="read-only"`, `--agent plan`, `--mode plan`) — M3 proves the daemon passes it.
`models.rs`: `model_choices(engine)` (claude: Default, `opus`, `sonnet`, `haiku`; others: Default + free text, validated) and `context_window(engine, model) -> Option<u32>` for the ring (unknown → empty ring with tooltip).

### 2.5 Store (`forge-store/migrations/0002_agentic.sql`, version 2)
`sessions` += `last_active_ms`, `settings_json`; `turns(id, session_id, n, mode, engine, model, effort, started_ms, ended_ms, outcome, resume_token, input_tokens, output_tokens, cost_usd_micros, checkpoint_ref, UNIQUE(session_id,n))`; `kv(key,value)` (last project). Trait adds: `begin_turn`, `end_turn`, `turns`, `last_resume_token`, `update_session`, `delete_session`, `kv_get`, `kv_set`. Resume tokens are never logged or put in events beyond the existing `engine.session_started` payload.

### 2.6 Checkpoints (`forge-git`, uses `ProcessFence::command`, argv only)
```rust
pub struct Checkpointer { fence: ProcessFence, scratch: PathBuf /* inside data folder */ }
impl Checkpointer {
    pub async fn snapshot(&self, repo: &Path, s: SessionId, n: u32) -> Result<Option<CheckpointRef>, GitError>; // None = not a git repo / no git
    pub async fn restore(&self, repo: &Path, to: &CheckpointRef) -> Result<Restored, GitError>;  // takes a `pre-rewind` ref first
    pub async fn branch(&self, repo: &Path) -> Option<String>;
}
```
Snapshot: private `GIT_INDEX_FILE` in `scratch` → `git add -A` (respects `.gitignore`) → `write-tree` → `commit-tree -p <previous checkpoint|HEAD>` → `update-ref refs/forge/checkpoints/<session>/<n>`. The user's index, branch and HEAD are never touched. Restore: snapshot current as `…/pre-rewind-<t>`, delete files added since the target (paths checked inside the repo root), then `read-tree` + `checkout-index -a -f` from a private index. Rewind refused while a turn runs. Rewind restores **files only**; the engine's own conversation still remembers later turns, so the next prompt after a rewind gets a one-line Forge note ("files were rewound to checkpoint N"). Not a git repo: checkpoints off, header shows "No checkpoints (not a git repo)".

### 2.7 Resume
Per `(session, engine)` the last non-null `resume_token` is passed in `TurnRequest.resume`. Switching engine mid-session starts that engine fresh (no shared memory); the transcript shows a notice. Resume across Forge restarts works because tokens are in the store.

## 3. The screen (`forge-ui`, wired by `forge-app`)
Layout = canvas: title bar 40 · body [sessions 250 | centre flex (min 520) | Heads 430] · status bar 24. Every size/colour from `Theme` (DESIGN.md).

- **Bridge.** `forge-ui::agent::AgentPort` trait (`send(UiCommand)`, `drain(budget) -> Vec<PortEvent>`, `link() -> LinkState`); `forge-app::agent_link` implements it on the link thread (the `Client` moves there; mpsc in, `Arc<Mutex<Inbox>>` out, `ctx.request_repaint()` on arrival, ≤ 30 Hz while streaming, none when idle). `FakePort` for tests and `--screenshot`.
- **Title bar (merged, D22 superseded by D66).** Windows: `with_decorations(false)`; our bar draws min/max/close (46 × 40 hit boxes), drags with `ViewportCommand::StartDrag` (native snap), 6 px resize borders with `BeginResize`, double-click toggles maximize, maximized hides the resize border. macOS: native traffic lights kept via transparent title bar + full-size content view, bar leaves 78 px left padding. Pure `chrome::region_at(pos, size, maximized) -> Region` is unit-tested; real behaviour is checked in one announced manual run. Known limit: the Windows 11 snap-layout flyout on hover over maximize needs a native `WM_NCHITTEST` hook (more unsafe in `os.rs`); not in M3, recorded in D66. Contents per canvas: logo, Code|SEO|Automations, project button + menu (recent projects from the store, **Open folder…** via `rfd`; Clone/New/Link stay disabled), branch chip, Agentic|IDE (IDE disabled until M5), search box (Ctrl+K inert until a palette exists), "N agents" chip = running turns, Browser button, 3 layout toggles (left, bottom, right), Settings. Disabled controls use `text_disabled` and a tooltip naming the milestone.
- **Sessions sidebar.** Active = Running + PlanWaiting; Earlier = the rest by `last_active_ms` (relative time: `1h`, `Mon`, `28 Nov`). Filter box (case-insensitive substring), `+` and **New session** (creates, selects, focuses the composer). Virtualized by row. Title = first prompt truncated to 40 chars until renamed.
- **Transcript.** `TranscriptModel::apply(&Event)` folds events into `Vec<Block>`: `User`, `Assistant(MdDoc)`, `Thinking` (collapsed line), `ToolGroup`, `PlanCard`, `Notice` (error, interrupted, timed out, engine switched, rewound), `CheckpointRow`, `AskFooter`. Tool calls: consecutive calls group into one muted line (`▸ Explored the code · 3 file reads, 1 search · 0.4 s`; edits → `Edited 2 files`, runs → `Ran 3 commands`; classification by tool name per engine in `tool_kind.rs`, tested against the M2 fixtures); click expands rows. Plan card: a Plan-mode turn whose final text has a numbered/bulleted list → card "Plan · N steps" with **Approve** (sends a Build turn with `approves_plan`; card shows "approved by you") and a hint to type changes. `VirtualList` (pure: prefix sums of measured heights, estimate for unmeasured, binary search for the visible range, stay-at-bottom, anchor on remeasure, width change invalidates) lays out only visible blocks; markdown and highlight results are cached per block. Streaming block re-parses coalesced deltas only.
- **Composer** (canvas order). Status slot (one item by urgency: plan waiting → running "Working · 12 s · 5 tool calls" → last error; hidden otherwise); box 12 px radius; text area 2 rows growing to 10, Enter sends, Shift+Enter newline; attachment chips (`×` removes); `+` · engine/model chip · effort chip (hidden if `!capabilities.effort`) · `Agent: default` · Build|Plan|Ask · context ring · ⋯ · Send (↑) which becomes Stop (■) while the session runs. Mode and engine/model/effort persist per session (`SessionSettings`).
- **Ask footer.** Under each Ask answer, muted 11.5 px: `Ask · haiku · 1.2k in · 340 out · $0.0031`; engines that report no cost say `cost not reported by Codex` (D56: nothing invented).
- **Heads panel.** Header "Heads" + muted "none"; body is the empty state (copy below). No Hydra code.
- **Status bar.** branch · "N running" · daemon link state (Connecting/Connected/Failed) on the left; `Terminal` (inert until M5) and `Forge 0.1` right. "Index synced" and "Remote" return with M6 and M13; showing them now would be untrue.

## 4. Crates
- **Markdown: `pulldown-cmark`** (MIT, pure Rust, tiny; tables enabled). Own egui renderer so blocks stay cacheable and virtualizable. Rejected: `egui_commonmark` (egui-version coupling, pulls its own highlighter, renders immediately, hard to virtualize).
- **Highlighting: `tree-sitter-highlight`** (MIT) plus grammar crates for rust, javascript, typescript/tsx, json, python, bash, html, css, toml. Reused by the M5 editor (ARCHITECTURE already names tree-sitter). Unknown language or > 2000 lines → plain mono. Rejected: `syntect` (MB-sized syntax dump, regex engine, slow first load).
- **Download beyond cargo: none.** Grammars compile C with the MSVC build tools already used for `rusqlite`; sources land in `CARGO_HOME` under `G:\Forge\.toolchain`. Worker: pin current versions, run `cargo deny`, confirm the `tree-sitter` ABI of `tree-sitter-highlight` matches each grammar; a grammar that is not MIT/Apache or does not build is dropped, not patched.
- Font: add **Inter Medium 500** (OFL, embedded; the canvas buttons use it, D21 said "when a screen uses it"). Italics are egui's synthetic skew. No other font.

## 5. Slices (one worker, in order; each compiles and tests alone)
| # | Slice | Owns | Public API | Tests (names) | Serves |
|---|---|---|---|---|---|
| S1 | Contracts, store, mode policy | `forge-core/src/{agent.rs,ipc.rs}`, `forge-store/{migrations/0002_agentic.sql,src/*}`, `forge-engines/src/{modes.rs,models.rs,registry.rs (dash guard)}` | `AgentMode`, `StartTurn`, `AgentEvent`, `ModelId`, 9 requests, `resolve`, `model_choices`, `context_window`, new `Store` methods | `agent_wire_json_snapshot`, `model_id_rejects_leading_dash_and_controls`, `ipc_start_turn_rejects_bad_model`, `migrate_v2_adds_turns_and_kv`, `store_turn_roundtrip_and_resume_token`, `plan_and_ask_never_resolve_to_build`, `ask_uses_cheap_model_claude_haiku`, `launch_modes_match_d61_per_engine` (all 4 engines, via `build_launch`), `no_engine_launch_uses_bypass_flags` (existing) | Build/Plan/Ask enforced |
| S2 | Turn service + checkpoints | `forge-daemon/src/{turns.rs,server.rs,lib.rs}`, `forge-daemon/Cargo.toml`, `forge-git/src/lib.rs` | `TurnService`, `Checkpointer` | `turn_streams_events_in_order_over_ipc`, `delta_coalescer_merges_and_flushes_before_other_events`, `busy_counter_is_one_during_a_turn_and_zero_after`, `second_start_on_busy_session_is_refused`, `interrupt_ends_turn_once_and_leaves_no_orphans`, `resume_token_is_reused_next_turn`, `engine_switch_starts_fresh_and_notes_it`, `plan_turn_launches_read_only` / `ask_turn_launches_read_only` / `build_turn_launches_build` (fake engine records its mode), `checkpoint_snapshot_leaves_user_index_and_head_untouched`, `rewind_restores_files_and_removes_added_ones`, `rewind_takes_pre_rewind_ref`, `rewind_refused_while_running`, `no_git_means_no_checkpoints`, `daemon_shutdown_interrupts_turns`; `#[ignore]` live: `live_ask_cannot_write_{claude,codex,opencode}` (asks the engine to create a file; asserts none exists) | Build/Plan/Ask enforced; daemon survives window; resume; rewind |
| S3 | Tokens, chrome, shell, bridge | `forge-ui/src/{theme.rs,chrome.rs,title_bar.rs,shell.rs,agent/port.rs,sample.rs}`, `forge-ui/assets/fonts/Inter-Medium.ttf`, `forge-app/src/{agent_link.rs,daemon_link.rs,main.rs}` | new `Theme` constants (§7), `chrome::region_at`, `AgentPort`, `FakePort`, 3-pane `Shell` | `tokens_css_matches_theme`, `title_bar_is_40px_with_all_canvas_controls`, `region_at_resize_drag_and_buttons`, `maximized_hides_resize_border`, `no_hardcoded_colours_outside_theme` (existing), `fake_port_drains_in_budget`, `agent_link_roundtrips_open_project_and_start_turn` (real daemon in-process) | single title bar; canvas match |
| S4 | Transcript engine | `forge-ui/src/transcript/{model.rs,virtual_list.rs,markdown.rs,highlight.rs,tool_kind.rs,blocks.rs}`, `forge-ui/Cargo.toml` | `TranscriptModel`, `VirtualList`, `MdDoc`, `highlight(lang, src)` | `fold_{claude,codex,opencode,cursor_agent}_fixture_blocks` (insta), `tool_calls_group_and_summarise`, `plan_text_becomes_plan_card`, `ask_turn_gets_cost_footer`, `rewound_turns_are_marked`, `virtual_list_visible_range_and_anchor`, `markdown_snapshot_*`, `markdown_links_only_http_https`, `highlight_rust_tokens`, `unknown_language_is_plain`, `transcript_10k_lays_out_only_visible_blocks`, ignored `transcript_10k_frame_budget` | 10k at 60 fps; markdown, code |
| S5 | Sessions, composer, popups, wiring | `forge-ui/src/{sessions.rs,composer/*,popups.rs,heads_panel.rs,status_bar.rs}`, `forge-app/src/main.rs` | `SessionsPanel`, `Composer`, menus, `RewindDialog` | `sessions_split_active_and_earlier`, `filter_matches_case_insensitive`, `send_becomes_stop_while_running`, `enter_sends_shift_enter_newlines`, `mode_and_engine_persist_per_session`, `effort_chip_hidden_without_capability`, `status_slot_picks_most_urgent`, `rewind_dialog_confirm_sends_rewind`, `heads_panel_is_empty_state`, end-to-end `agentic_flow_with_fake_engine` (open project → new session → Plan → Approve → Build → Rewind) | all canvas pieces |
| S6 | Acceptance | `docs/{ROADMAP,DECISIONS,CHANGELOG,HANDOFF}.md`, `docs/evidence/M3/*`, `docs/screens/m3-*.png` | — | screenshot of the sample session; perf numbers; live smoke output | sign-offs |
S6 also runs one `reviewer` pass. Gate **G1** before S3: the user approves §6 (the states the canvas does not draw), or says to skip the canvas step; S1–S2 need no UI and can start now.

## 6. Not on the canvas — built in canvas style (user checks these)
Colours/sizes/radii are existing tokens only; copy tone = the canvas's short sentences.
1. **Ask cost footer**: one muted 11.5 px line under the answer (`text_muted`), no box.
2. **`+` menu**: popup like ProjectMenu (r10, `surface_2`, `border_strong`, shadow): *Attach file…* (picker), *Mention file* (inserts `@`), *Set goal…* disabled "Planner, M8".
3. **Engine/model picker**: same popup; one row per detected CLI (name, version right-aligned), under the active one its model rows (Default, aliases) and a "Custom model…" text row; undetected engines listed disabled with "Not installed".
4. **Effort picker**: popup with the engine's accepted levels.
5. **⋯ session menu**: *Rename…*, *Ask model*, *Idle timeout* (10 min / 30 min / 1 h), *Delete session…* (confirm dialog).
6. **Rewind confirm**: centred dialog (r12, `surface_2`): "Rewind files to checkpoint N? Changes from later turns will be reverted. A snapshot is kept so you can undo." Buttons Cancel / **Rewind** (primary). Thin `CheckpointRow` after each turn: "Checkpoint 3 · Rewind" (Rewind on hover).
7. **Empty states**: no project ("Open a folder to start. Sessions live in a project."); no sessions ("No sessions yet" + New session); empty transcript ("What should we work on?"); Heads ("No heads yet. When a Hydra pair is on, the lead spawns them here."); no engine installed ("No agent CLI found. Install Claude Code, Codex, opencode or Cursor, then reopen Forge.").
8. **Turn notices** (inline, `text_muted`, error in `error`): interrupted, timed out (idle/ceiling), engine failed (message), engine switched, rewound.
9. **Single-engine variants of Hydra items**: composer chip `Claude · opus` instead of `Opus 5.5 → Codex ×2`; header chips show engine·model only (no "own worktree"); status slot has no "Lead waiting · heads" row; placeholder "Describe the change… @ file" (no `/pair`, `/agent`).
10. **Disabled title-bar items** (Browser, bottom panel, Settings, IDE switch, search palette) and the plan card's all-or-nothing ticks (steps stay ○ until the approved turn ends Completed, then all ✓; per-step progress is Hydra-era).

## 7. Theme constants the worker adds (values in `design/tokens.css`)
`syntax` group (keyword `#C4A7E7`, string `#9CCFD8`, function `#EBBCBA`, text `#E0DEF4`, comment `#6E6A86`, number `#F6C177`, from `IDE.dc.html`); `dot_idle #3F3F46` (older sessions); `engine_claude #E8875B` (engine dot); `thinking #8E8E95`; `user_bubble` = existing `hover_strong` (`#1C1C1E`); `card_bg` = existing `seg_bg` (`#121213`); `chip_dot_*` sizes 6/7/8; `sizes.composer_max_width 700`, `sidebar 250`, `right_panel 430`, `ring 20`, `send_btn 28`, `small_btn 26`, `title_btn_w 46`; fonts `FONT_MEDIUM`/`font_medium()`; text size `chip 11.5`, `chip_small 10.5`. `#6B6B70` (verifier dot, M4) ≈ `text_disabled #6B6B72`: reuse, no new token.

## 8. Acceptance mapping (ROADMAP M3)
| Criterion | Proof |
|---|---|
| Canvas match + sign-off | `--screenshot` (existing path; never starts the daemon, D39) with `FakePort` sample session ("sample data" label in code only) → `docs/screens/m3-agentic.png`; `ui-builder` compares against the canvas; user signs off. One announced real-window run for title-bar drag/snap/resize/min/max/close. |
| 10k messages at 60 fps | headless: `transcript_10k_lays_out_only_visible_blocks` (debug, structural: ≤ 40 blocks laid out) and `transcript_10k_frame_budget` (`--release --run-ignored only`): `egui::Context::run` + tessellate at 1440×900 for top/middle/bottom and a 300-frame scroll; p99 ≤ 16 ms, p95 ≤ 8 ms; numbers to `docs/evidence/M3/transcript-frames.txt`. Measures CPU layout/tessellation, not GPU raster (state this in the evidence). |
| Build/Plan/Ask enforced per engine | S1 `launch_modes_match_d61_per_engine`, S2 fake-engine mode tests + ignored live `live_ask_cannot_write_*`; cursor-agent stays unverified (not installed). |

## 9. Decisions to record (D63–D70)
D63 turn service in the daemon, transcript = projection of the event log · D64 mode policy (Plan/Ask read-only with prompt framing; Ask model per engine) · D65 checkpoints as hidden-ref snapshot commits via private index; rewind = files only, with pre-rewind ref · D66 frameless window (supersedes D22), no Win11 snap-layout flyout yet · D67 `pulldown-cmark` + `tree-sitter-highlight` · D68 protocol 2 and delta coalescing (100 ms / 8 KiB) · D69 Inter Medium embedded · D70 `ModelId`/`EffortLevel` validated at the IPC edge.

## 10. Risks
- **R1** Protocol bump vs a daemon left running from an older build: link must stop and respawn it; test with a stale-protocol fake.
- **R2** egui 0.38 viewport API names (`BeginResize`, `StartDrag`, macOS title-bar options) are from memory; S3 verifies against the vendored source first. If undecorated resize is flaky on Windows, fall back to a native frame with extended client area (needs `os.rs` FFI; ask first).
- **R3** Event volume: a long session replays many events; replay and folding happen in budgeted batches, never in one frame.
- **R4** Cross-paragraph text selection is not supported (per-block selection and Copy buttons only).
- **R5** `git add -A` per turn is O(files); runs in `spawn_blocking`; on failure the turn still ends and shows a notice.
- **R6** Codex resume with a different model for Ask is unverified; the ignored live test covers it.
- Process: `claude`/`codex` live tests spend the user's quota; keep them `#[ignore]`.

## 11. Open product questions (recommended answers)
1. **Projects that are not git repos: checkpoints?** Recommend: off, with a visible "No checkpoints" note; never run `git init` on the user's folder.
2. **Rewind and the engine's memory.** Rewind restores files only; the engine still remembers later turns, so Forge adds a note to the next prompt. True conversation rewind needs per-engine fork support we have not measured. Recommend: accept for M3.
3. **Ask model defaults.** Claude `haiku` alias; Codex/opencode/Cursor use their own default (no cheap model known). Recommend: accept, changeable in ⋯ → Ask model.
