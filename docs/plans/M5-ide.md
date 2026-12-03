# M5 — IDE mode: architecture plan

Architect output, 2026-12-03. Design only, no code. Canvas: `design/canvases/IDE.dc.html` (build exactly to it). Decisions are numbered D90+ here; the Lead renumbers. Principles applied (leaf skills read): boundary-discipline, separate-before-serializing-shared-state, subtract-before-you-add, make-operations-idempotent, model-the-domain, exhaust-the-design-space.

## 1. Problem and constraints

Add the IDE layout (Agentic | IDE switch in the title bar is drawn in M3 but `Shell` has no layout state): Explorer with git badges, an editor that stays smooth at 50k lines, a real terminal that survives UI restarts, source control with hunk staging, bottom tabs, right panel Agent | Heads. Constraints found while grounding:
- The daemon owns processes and long state (ARCH, D63); UI is an IPC client. The event hub **persists every event to SQLite** (D38), so PTY bytes can never travel as hub events.
- Every child goes through `ProcessFence` and a kill-tree job (D50/D52); no console window (D23/D31); all Win32 FFI in `forge-paths/src/os.rs` (D32); `notify` (CC0) is not in `deny.toml` (D35).
- M3 already has: tree-sitter highlighter with 6 semantic tokens = the canvas's 6 syntax colours (`transcript/highlight.rs`, capped at 2000 lines), `forge-git::Checkpointer` (CLI via fence, refs `refs/forge/checkpoints/<session>/<n>`, n = state **after** turn n, 0 = before the first), `AgentPort`, virtual list, M3 transcript+composer.
- Canvas sizes differ from tokens: explorer 230, IDE right panel 380 (tokens say 430), tab bar 34, breadcrumbs ~26, bottom panel 190, editor line 20 px at 12.5 px mono, 3 px gutter lane, 48 px line-number column.
- M4 (parallel) owns `forge-hydra`, `forge-mcp`, `heads_panel.rs`, a Heads data model. M5 reuses M3 composer and M4 Heads panel unchanged.

## 2. Usage (caller's view)

```rust
// UI: editor (no IPC on keystrokes; buffers live in the UI process)
let doc = Document::open(&path)?;                         // reads, detects EOL/BOM, builds Rope, stat+hash stamp
doc.edit(Edit::insert(at, "x"));                          // rope edit + undo log, O(log n)
match doc.save(SaveMode::IfUnchangedOnDisk) { Saved | Conflict(DiskState) | Err(..) }
// UI: terminal (daemon-owned PTY; bytes in, bytes out)
let t = port.term_open(TermSpec::shell(project), size);   // -> TermId, reply TermOpened
port.term_attach(t);                                      // reply: replay bytes, then TermData frames
let model = TermModel::new(size, scrollback: 5_000);      // forge-term, UI side, no egui
model.feed(&bytes); let rows = model.visible_rows();      // Vec<Row{ runs: Vec<Run{text, fg, bg, flags}> }>
port.term_input(t, key_to_bytes(&key, model.modes()));
// UI: source control (daemon-owned RepoService; short request/response, git CLI via fence)
port.repo_status(project);                                // -> RepoStatus{branch, entries[], ahead/behind none}
port.repo_stage_hunk(project, HunkRef{path, side, hash}); // -> Ok | Stale | IndexLocked
```

## 3. Candidates (structurally different) and the pick

| | A. Daemon owns processes + git; UI owns documents (**recommended**) | B. Daemon owns the whole workspace (documents, watcher, git, PTY) | C. UI owns everything (PTY in-process, no new daemon surface) |
|---|---|---|---|
| State owners | PTY+ring, git ops, dev server: daemon. Buffers, tree, watcher, VT grid: UI. | Everything: daemon. UI = thin view over `Doc*` requests. | Everything: UI process. |
| Terminal restart survival | Yes (ring replay) | Yes | **No** (dies with window; breaks M5 Accept and D52) |
| Keystroke path | local, 0 IPC | IPC per edit, or a local optimistic copy = **split ownership** | local |
| New protocol surface | 2 request families (`Repo`, `Term`) + 1 stream frame | ~25 requests (open/edit/save/undo/find/watch) | none |
| Daemon RSS budget (<60 MB) | untouched (ring 4 MiB/terminal) | 50k-line buffers + highlight live in daemon: at risk | untouched |
| Phone later (M13 terminal switch) | raw byte stream is xterm.js-ready | needs grid protocol | not possible |
| Verdict | deepest module per surface; each owner has one reason to exist | deep but wrong place for latency-critical state; rejects separate-before-serializing | simplest, violates D52/ARCH ("closing the window doesn't kill agents") |

Within A, two sub-decisions were also designed twice: (1) VT parser **in the daemon** (`alacritty_terminal::Term` there, grid diffs on the wire) vs **in the UI** over a raw ring. Daemon-side puts 10k rows × cols × 24 B (~30 MB) per terminal in a <60 MB daemon, leaks cell types onto the wire, and cannot serve xterm.js. Chosen: raw ring in the daemon, parser in the UI. (2) git via `gix` vs CLI: chosen CLI (section 6).

Interface depth: `PtyHost` hides ConPTY/openpty, job adoption, ring, resize, exit handling behind ~6 methods; `TermModel` hides the whole VT state machine behind `feed`/`visible_rows`/`resize`/`selection_text`; `RepoService` hides argv, porcelain-v2 and unified-diff parsing, patch building, lock retries behind domain types (`RepoStatus`, `FileDiff`, `HunkRef`); `Document` hides rope, EOL/BOM, undo, stamp. No wire/git/alacritty type is public (boundary-discipline).

## 4. Crates (licences checked on crates.io 2026-12-03; re-run `cargo deny` in each slice)

| crate | use | licence | note |
|---|---|---|---|
| `portable-pty` 0.9.0 | PTY (ConPTY on Windows, openpty on macOS) | MIT | daemon only. Justified: ConPTY quirks (conpty.dll sideload, resize, close-with-pending-read) and the macOS twin come for free; D32 FFI rule is about **our** code. Cost: cannot pass `JOB_LIST`, so the tree is adopted into a kill-on-close job right after spawn (`os::adopt_into_job`, ~40 lines in `os.rs`). The shell is idle at a prompt at that moment, so D50's race does not apply. |
| `alacritty_terminal` 0.26.0 | `Term` grid + parser + selection + scrollback, **not** its `tty` module | Apache-2.0 | new crate `forge-term` only. Fallback if deny/compile weight is bad: `vt100` (MIT). Pinned `=`. |
| `ropey` 1.6.1 | text buffer | MIT (crates.io lists MIT OR Apache-2.0) | O(log n) line↔char, cheap `Rope::clone` so the highlighter and gutter-diff workers get a snapshot with no 2 MB copy. A `Vec<String>` would be simpler but cannot hand a snapshot to a worker. ropey 2.0 is still beta: not used. |
| `ignore` 0.4.x | `.gitignore`-aware dimming (matchers per directory, cached) | Unlicense OR MIT (MIT allowed) | listing uses `std::fs::read_dir`; ignored entries stay visible but dimmed. |
| `similar` 2.7 | gutter line diff, in a worker | Apache-2.0 | already in `Cargo.lock` via insta; becomes a direct dep of `forge-ui`. |
| `regex` | find/replace | MIT/Apache | already in lock. |
| `notify` | **not used** | CC0-1.0, not in allow list | polling watcher instead (D97, open question 2). |
| `gix` | **not used** in M5 | MIT/Apache | see section 6. |

## 5. Module map and public APIs (sketch only)

```
crates/forge-core/src/ipc_term.rs   TermId, TermKind{Shell,DevServer,Task}, TermSpec, TermInfo, TermRequest, TermReply, TermExit
crates/forge-core/src/ipc_repo.rs   RepoStatus, StatusEntry{path, index:State, worktree:State, orig}, FileDiff, Hunk, HunkRef{path, side, hash}, RepoRequest, RepoReply, RepoError{Stale,IndexLocked,BusyProject,NotARepo,Refused(String)}
crates/forge-core/src/ipc.rs        +Request::Term(TermRequest), +Request::Repo(RepoRequest), +Reply::*, +ServerMsg::TermData{term,seq,data}  (PROTOCOL_VERSION bump, see risks)
crates/forge-daemon/src/terminals.rs  struct Terminals; PtyHost; ByteRing(4 MiB, absolute byte seq); handle(req)->reply; holds BusyCounter while a foreground command runs
crates/forge-daemon/src/repo.rs       struct RepoService (uses forge-git); single-flight status; shares the work-tree claim used by rewind (D71)
crates/forge-git/src/{status,diff,stage,branch}.rs   pure parsers + argv builders + async runners over the existing raw_git
crates/forge-paths/src/os.rs        +adopt_into_job(pid)->TreeGuard (Win job KILL_ON_CLOSE; unix: process-group), +terminate_tree for it
crates/forge-term/                    TermModel (alacritty Term + vte Processor), key_to_bytes, Run/Row, selection, no egui, no I/O
crates/forge-ui/src/ide/            mod.rs (IdeLayout), activity.rs, explorer/{tree,watch,badges}.rs, bottom.rs, right.rs, scm/{panel,diff_view,branch_popup}.rs, terminal_view.rs, dev.rs
crates/forge-ui/src/editor/         document.rs (Rope, EOL, undo, stamp, save), view.rs (virtualized painter, input), highlight_job.rs, gutter.rs, find.rs, tabs.rs, breadcrumbs.rs, conflict.rs, hot_exit.rs
crates/forge-ui/src/syntax.rs       lifted from transcript/highlight.rs: language_for_path(), highlight_source(lang, src, max_lines: Option<usize>); transcript keeps its cap
```

Key signatures (`unimplemented!()` bodies):
```rust
pub trait IdePort { // extends AgentPort calls; fire-and-forget + PortEvent replies, like M3
  fn term_open(&mut self, spec: TermSpec, size: TermSize) -> PortCommandId;
  fn term_attach(&mut self, t: TermId) -> PortCommandId;   // replay then live; idempotent: client drops seq < expected
  fn term_input(&mut self, t: TermId, bytes: Vec<u8>);     fn term_resize(&mut self, t: TermId, size: TermSize);
  fn term_close(&mut self, t: TermId);                     fn term_list(&mut self, p: ProjectId) -> PortCommandId;
  fn repo_status(&mut self, p: ProjectId) -> PortCommandId;
  fn repo_diff(&mut self, p: ProjectId, t: DiffTarget) -> PortCommandId;
  fn repo_blob(&mut self, p: ProjectId, path: RelPath, at: BlobRef) -> PortCommandId; // Head | Index | Checkpoint(session,n)
  fn repo_stage(&mut self, p: ProjectId, op: StageOp) -> PortCommandId; // File | Hunk(HunkRef) ; Unstage*; Discard* (confirmed in UI)
  fn repo_commit(&mut self, p: ProjectId, msg: String) -> PortCommandId; fn repo_branches(..); fn repo_switch(.., name: BranchName);
}
pub enum DiffTarget { WorkingTree{path}, Staged{path}, CheckpointTurn{session, n, path}, Raw{title: String, patch: Vec<u8>} } // Raw = M4's "Head 2 diff" tab, no M4 coupling
pub enum DocState { Clean, Dirty, ConflictOnDisk(DiskState), DeletedOnDisk, ReadOnly(ReadOnlyWhy) }  // one enum, no booleans (model-the-domain)
pub struct Stamp { mtime: SystemTime, len: u64, hash: u64 }       // save compares stamp, writes temp-in-same-dir then renames (idempotent)
```

## 6. How each part works

**Explorer.** Lazy: a dir is listed on first expand (`read_dir`, sorted dirs-first, chunked paint via the virtual list so a 10k-entry dir is fine). Ignored entries dimmed via cached `ignore` matchers. Git badges (M, A, D, U, R, C) come from `RepoStatus`; folders get a roll-up dot computed from changed paths. Watching: a worker polls only expanded dirs + open files every 1.5 s while the window is focused (0 wake-ups when unfocused), debounced; any change, window focus, save, stage and every `turn.ended` event trigger one coalesced `repo_status`. Context menu: new file/folder, rename (inline), reveal, copy path, delete. Delete moves to `<project>/.forge/trash/<ts>/` (not the OS recycle bin, which sits on C:/home), restorable, refused while a turn runs (D71 rule).

**Editor.** Custom painter, not `TextEdit` (cannot virtualize). Layout per visible line only, galley cache keyed by (line version), long lines (>2000 chars) laid out only for the visible column window. Single cursor + selection in char indices (grapheme-aware moves), undo log with 500 ms coalescing, auto-indent, indent/outdent, go-to-line, Ctrl+F/H find (regex/case/word, count, replace one/all = one undo step), breadcrumbs = project-relative path segments (click reveals in the explorer; no symbol breadcrumbs yet). Highlight: worker thread, per buffer version, 150 ms debounce, input = `Rope` clone, output = compact spans (`u32,u32,u8`); until it arrives the visible lines paint plain, stale spans are line-shifted. Plain above 8 MB or for unknown languages; not UTF-8 → read-only banner; binary → placeholder; above 64 MiB refused. **Conflict-safe save:** `Stamp` taken at load and at every save. Clean buffer + file changed on disk (an agent edited it) → silent reload keeping cursor, with a 1.2 s "changed" flash and the agent gutter. Dirty buffer + changed on disk → banner `Changed on disk · Reload · Keep mine · Compare` (Compare opens a `DiffTarget::Raw` tab); Ctrl+S while conflicted asks Overwrite / Cancel. Deleted on disk → banner, Save recreates. Atomic write, EOL/BOM preserved. Hot-exit: dirty buffers copied to `<project>/.forge/hotexit/` after 1 s idle, offered back on reopen (cut first if time is short).

**Gutter, 3 px lane.** Computed in a worker with `similar` between a base text and the current rope, debounced 200 ms, so it updates on unsaved edits without a process. Two layers: **agent** (base = blob at checkpoint n-1 of the active session's latest turn that touched the file, via `repo_blob(Checkpoint)`; paints `ok` green, matches canvas lines 4, 7, 8) and **uncommitted** (base = `HEAD`; paints `warn` amber for modified, deleted = 3 px `error` notch). Agent wins where they overlap. Hover shows kind and a small peek; click opens the file's diff. `similar` vs git's own diff can place hunk edges slightly differently; staging always uses git's output.

**Terminal.** `Terminals` in the daemon: `open` resolves the shell (setting `terminal.shell` in the store kv, else Windows `pwsh.exe` → `powershell.exe` → `cmd.exe`; macOS `$SHELL` else `/bin/zsh -l`), builds env from the project `ProcessFence` + `TERM=xterm-256color`, `COLORTERM=truecolor`, spawns with portable-pty, adopts the pid into a kill-on-close job, runs one reader thread per PTY into `ByteRing` (absolute `seq`, 4 MiB) and a bounded per-attachment channel coalescing 8 ms / 64 KiB. Attach = under one lock register the subscriber and copy the ring, so replay-then-live has no gap or duplicate (same shape as D38); a lagging attachment is dropped and re-attached from the ring. Ring start is trimmed to a line boundary and prefixed with `ESC[0m`. UI: `TermModel` per terminal; resize = last focused client wins, debounced; scrollback 5 000 rows (~14 MB at 120 cols; budget UI <150 MB). Input: `key_to_bytes` is a pure function (arrows honour application-cursor mode, F-keys, Ctrl+letter, Alt = ESC prefix, bracketed paste, AltGr = Ctrl+Alt is never a shortcut); Ctrl+C copies when a selection exists, else sends 0x03. Exit: `term.exited{code}` lifecycle events (low rate, safe for the hub) and an in-pane "exited with code N · Restart" row. Closing a terminal drops its `TreeGuard` and kills the tree (D52). A shell at a prompt does not keep the daemon alive; a running foreground command does (job `ActiveProcesses > 1`, `BusyCounter`, D41), and Quit warns when one runs.

**Dev server (`▶ Run dev`).** One more `TermKind::DevServer` PTY session, shown in Output, not in the Terminal tab list. Command: user setting, else detected (`package.json` `scripts.dev` with the package manager from the lockfile; `Cargo.toml` → none). Not detected → popover to type one. Launched as `<shell> -c/-Command <line>`, fenced, tree-killed on Stop, on project close and on daemon exit. Title-bar button becomes `■ Stop dev` + port chip (best-effort regex on output); a non-zero exit shows an `error` chip that opens Output. This is the "explicit Forge-managed process" promised by D52.

**Source control.** All git goes through `RepoService` in the daemon with the fence: `git --no-optional-locks status --porcelain=v2 -z --branch` (polls never take `index.lock`, so they cannot collide with an agent's git), `diff --no-color --no-ext-diff -U3 [--cached] -- path`, `add`/`restore --staged`, `commit -F -` with `GIT_EDITOR=true GIT_TERMINAL_PROMPT=0`, `branch --list`, `switch`. **Hunk staging:** `FileDiff` is parsed from bytes (CRLF and "\ No newline" kept); `StageHunk` re-runs the diff, finds the hunk whose body hash equals `HunkRef.hash` (else `Stale`, the UI refreshes), builds a one-hunk patch, `git apply --cached --check` then `git apply --cached --recount` (`--reverse` to unstage). Re-sending a completed op returns `Stale`/no-op, never a double apply. Index lock held by someone else: 3 retries over 150 ms, then `IndexLocked`. Untracked, renamed, mode-change and binary files stage whole-file only. Discard (file/hunk) and branch switch are refused while any session in the project runs (D71) and take a safety snapshot first (`refs/forge/discards/<ts>`, via `Checkpointer`). No push/pull/merge/rebase in M5. **Why CLI, not `gix`:** hunk staging needs `git apply --cached` (gix has no apply); hooks, filters, autocrlf and worktrees must behave exactly as the user's git; gix adds a large compile cost to every milestone build. `gix` stays an option for read-only fast paths later (ARCHITECTURE's "gix where possible" is narrowed for M5).

**Bottom panel and right panel.** Tabs Terminal | Problems | Tests | Output. Real in M5: Terminal (multi-terminal strip, `+`, shell label like canvas "bash · nedware-v2"), Output (dev server stream and git hook/commit output; channel dropdown), Tests (minimal: "Run tests" with a detected command in a `TermKind::Task` PTY, shows exit status and duration; no parsing, parsing comes with M8 Tests). Problems is a placeholder with no count (no invented numbers) until a language server or `cargo check` parser exists. Right panel: tab strip Agent | Heads · n; Agent = M3 transcript + composer in 380 px (the canvas's Apply/Reject/Open diff buttons stay M3 behaviour); Heads = M4's panel, untouched. Layout, panel sizes, open tabs and scroll are saved per project in the store kv through the existing link.

## 7. Slices in build order

| # | Slice (agent) | Owns (disjoint from M4) | Public API / output | Tests | Accept |
|---|---|---|---|---|---|
| S1 | IDE shell + Explorer (ui-builder) | `forge-ui/src/ide/{mod,activity,explorer/*,bottom,right}.rs`, `shell.rs` layout state, `theme.rs`+`tokens.css` (new tokens, section 9), `status_bar.rs` | `IdeLayout::show`, `Explorer`, `ExplorerAction` | `layout_switch_keeps_both_layouts_alive`, `tree_lists_lazily`, `ignored_entries_are_dimmed`, `watch_poll_detects_agent_write`, `tree_10k_dir_frame_budget`, `ide_tokens_match_canvas` | canvas match (screenshot via hidden `--screenshot`, D74) |
| S2 | Repo backend (rust-implementer) | `forge-git/src/{status,diff,stage,branch}.rs`, `forge-daemon/src/repo.rs`, `forge-core/src/ipc_repo.rs`, one `Request::Repo` variant | `RepoService`, pure parsers | fixture repo (`fixture_repo()` temp repo, no global config): `status_parses_porcelain_v2`, `stage_hunk_2_of_3`, `unstage_hunk`, `stage_hunk_crlf`, `stage_hunk_no_trailing_newline`, `stale_hunk_is_refused`, `stage_twice_is_noop`, `status_takes_no_index_lock`, `index_locked_retries_then_errors`, `discard_refused_while_turn_runs`, `discard_takes_safety_snapshot`, `commit_runs_hook_output_back`, `switch_branch_dirty_conflict_message` | staging hunks on a fixture repo |
| S3 | Terminal backend + model (rust-implementer) | `forge-daemon/src/terminals.rs`, `forge-paths/src/os.rs` (adopt_into_job only), `forge-core/src/ipc_term.rs`, `forge-term/*`, `Cargo` deps | `Terminals`, `TermModel`, `key_to_bytes` | `pty_child_console_is_not_visible` (probe through the PTY), `pty_echo_roundtrip`, `ring_attach_has_no_gap_or_duplicate`, `ring_wrap_trims_to_line`, `reattach_after_ui_drop_replays_scrollback`, `close_kills_grandchild`, `busy_only_while_command_runs`, `model_sgr_256_and_truecolor`, `model_alt_screen_roundtrip`, `key_to_bytes_table`, `terminal_feed_throughput` (release), `live_cargo_build_has_colours` (`--ignored`, fixture crate) | terminal runs `cargo build` with colours (headless: bytes through the real PTY into `TermModel`, assert coloured runs) |
| S4 | Editor (ui-builder) | `forge-ui/src/editor/*`, `forge-ui/src/syntax.rs`, `transcript/highlight.rs` becomes a thin caller | `Document`, `EditorView`, `Tabs` | `open_50k_lines_under_budget`, `editor_50k_lays_out_only_visible_lines`, `editor_50k_frame_budget` (release), `highlight_50k_is_off_thread_and_cancels_stale`, `save_conflict_clean_reloads`, `save_conflict_dirty_prompts`, `save_is_atomic_and_keeps_eol_bom`, `undo_groups_by_time`, `find_replace_all_one_undo`, `non_utf8_is_read_only`, `gutter_diff_marks` | 50k-line file smooth |
| S5 | Terminal view, dev server, bottom tabs (ui-builder) | `ide/terminal_view.rs`, `ide/dev.rs`, `ide/bottom.rs` panes | `TerminalView`, `DevButton` | `terminal_frame_budget`, `terminal_resize_debounced`, `dev_detect_from_package_json`, `dev_stop_kills_tree`, `terminal_exit_row_restart` | colours visible in screenshot with a sample byte stream |
| S6 | Source control UI + agent marks + wiring (ui-builder) | `ide/scm/*`, `editor/gutter.rs` agent layer, badges, branch popup | `ScmPanel`, `DiffView` | `scm_groups_and_empty_states`, `hunk_buttons_emit_stage_hunk`, `agent_layer_uses_turn_checkpoints`, `ide_flow_with_fake_engine` (real in-process daemon, fixture repo: agent edit → badge, gutter mark, stage hunk, commit) | staging hunks works end to end |

Order: S1, S2 and S3 and S4 can run in parallel (S1 UI, S2 daemon+git, S3 daemon+term, S4 UI; S2 first to merge, S3 rebases: both add one `Request::` family variant in `ipc.rs`, additive conflicts only). Then S5 (needs S1+S3), then S6 (needs S1+S2+S4). Then `test-engineer`, one `reviewer`; `security-auditor` is deferred by the user's standing decision (processes, files and git are touched, so the single final audit must list: PTY env/fence, `.forge/trash`, `git apply` patch input, discard).

## 8. Perf budgets and headless measurement (release, same style as `transcript_10k_frame_budget`, numbers to `docs/evidence/M5/`)
- Open 50k lines (~2 MB): `Document::open` < 30 ms; first painted frame with text < 150 ms (plain, highlight async); highlight done < 600 ms on a worker, never on the UI thread.
- Editor frame p95 < 4 ms at 1440×900 (scroll and typing); typing edit-to-frame p95 < 8 ms; layout counter proves only visible lines are laid out; memory for the 50k file < 40 MB.
- Gutter diff on 50k lines < 50 ms in the worker. Explorer: expand 10k-entry dir < 16 ms per frame (chunked). `repo_status` p95 < 300 ms on this repo, never blocks a frame.
- Terminal: feed ≥ 50 MB/s through `TermModel`; frame p95 < 3 ms at 200×50; PTY byte to model < 16 ms; attach replay of a full 4 MiB ring < 80 ms. Idle CPU ≈ 0: repaint only on data/input; the poller sleeps when unfocused.
Method: `egui::Context::run` headless, generated fixtures (50k-line TSX/Rust text, 10k files tree, 50 MB SGR stream), real PTY with a tiny emitter bin like `forge-process-test`.

## 9. States not on the canvas (canvas style: panel `#0F0F10`, text `#C8C8CC`, muted `#9A9AA0`, 12 px Inter, chips radius 6, buttons 28 px, banners 28 px tall `surface_2` with `border_strong`)
- **Editor, none open:** centred muted line "Open a file from the Explorer", second line `Ctrl+N new file`. **Loading** (>1 MB): thin `text_muted` progress line at the top of the editor, text appears plain first. **Banners** above the editor, never modal except save-overwrite: `Changed on disk` (`warn` dot), `Deleted on disk`, `Read-only: not UTF-8`, `Binary file`, `Too large to open`, `Plain text: syntax off for this file size`. **Dirty:** tab shows a 6 px `text_2` dot where × sits; closing asks Save / Don't save / Cancel (popup style, radius 10). **Find bar:** top-right of the editor, 340 px, input + `Aa` `.*` `W` toggles + `3/12` + ↑ ↓ ×, replace row below; matches `warn` at 25% alpha, current match `warn` outline. **Go to line:** the same slot, one input.
- **Explorer:** no project (centred "Open a folder" with the project-menu button), loading row, empty folder "Empty", unreadable row (`error` text, tooltip with the OS message), inline rename input (surface fill, `border_focus`), drag-over not supported in M5.
- **Terminal:** starting ("Starting shell…" muted), running, **exited** row `Process exited with code N` + `Restart` button, scrolled-up pill `↓ Latest` bottom-right, selection fill `selected`, no-shell-found error with the setting name, multi-terminal strip with `×` per tab and `+` (canvas has the right-aligned label and `+`). ANSI 16 colours derive from `ok`, `warn`, `error`, `review`, `syntax-*` and text greys (new `--ansi-*` tokens), never hex in widgets.
- **Bottom tabs:** Problems "No language server yet", Tests "No test run yet · Run tests", Output channel dropdown with "Dev server" / "Git", dev-server exit chip.
- **Source control:** not a repo ("This folder isn't a git repository."), clean ("No changes"), groups Staged / Changes / Conflicts with counts, per-row hover buttons (stage `+`, discard ↶), commit box disabled until staged ≥ 1 and message non-empty, hook/commit failure shown in Output with a red chip, detached HEAD chip shows short hash, no-commits-yet, `Refused: an agent is running` toast text on discard/switch, branch popup (list, filter, `Create branch from here`).
- **Right panel:** no session ("Start a session" button, same as M3 empty), Heads "none" (M3 empty state).
- **Title bar:** `▶ Run dev` states idle / starting / running (`■ Stop dev · :3000`) / failed (`error` dot) / not configured (popover).
- **Tokens to add (also `tokens.css`, NEW):** `--size-explorer 230`, `--size-ide-right-panel 380`, `--size-tab-bar 34`, `--size-breadcrumb 26`, `--size-bottom-panel 190`, `--size-gutter 3`, `--size-line-number-col 48`, `--text-editor 12.5`, `--text-editor-line 20px`, `--text-terminal 12` (line 19), `--color-line-highlight rgba(255,255,255,.05)`, `--color-line-number #55555A`, `--ansi-*` (16). `tokens_css_matches_theme` and `no_hardcoded_colours_outside_theme` keep guarding them.

## 10. New decisions (D90+, Lead renumbers)
D90 Terminals are daemon-owned PTYs; raw-byte ring with absolute seq; the UI parses; PTY bytes never go through the persisted hub (only lifecycle events do). D91 `portable-pty` for ConPTY/openpty (D31 exception), tree adopted into a kill-on-close job after spawn, no console window (test). D92 `alacritty_terminal` as parser/grid only, in `forge-term`. D93 Shell choice and fenced env for terminals. D94 Idle shell does not hold the daemon; a running command does; Quit warns. D95 IDE git = CLI through the fence in `RepoService`, `--no-optional-locks` for polling, hunks via `git apply --cached`; narrows "gix where possible" for M5. D96 Documents live in the UI (`ropey`), conflict-safe save protocol (`Stamp`, atomic rename, silent reload of clean buffers). D97 Explorer watching by polling, no `notify` (CC0, D35); `ignore` for dimming. D98 Gutter by `similar` in a worker; colour = origin (agent green / uncommitted amber); agent layer from checkpoints n-1 → n. D99 Explorer delete goes to `.forge/trash`; SCM discard and branch switch take a safety snapshot and are refused while a turn runs (D71). D100 Dev server is a Forge-managed PTY session (implements D52). D101 M5 perf budgets (section 8). D102 New IDE tokens.

## 11. Risks
- **ConPTY quirks** (close with a pending read can hang; output lost at exit; resize reflow). Mitigation: close on a helper thread with a 2 s timeout then drop; drain until EOF before `exited`; test `close_kills_grandchild`.
- **`alacritty_terminal` weight/licence tree** (pulls `polling`, `miow`, `windows-sys` duplicates). `cargo deny` first in S3; fallback `vt100`.
- **Ring wrap** can cut an escape sequence or an alt-screen entry; mitigated by line-boundary trim and SGR reset; a long-running full-screen app could still replay oddly.
- **Custom editor input**: IME, dead keys, AltGr, key repeat, clipboard. Budget a real manual pass on Windows; macOS never compiled (D26), so the editor and terminal key paths are unproven there.
- **Protocol collisions with M4:** `ipc.rs`, `server.rs`, `shell.rs`, `theme.rs`, `tokens.css` are shared hot files. Both plans add a `Request` family and likely bump `PROTOCOL_VERSION` (D68): the Lead should assign one number per merge order. Slices touch these files with additive edits only.
- **Git on huge repos**: status can take seconds; single-flight + trailing coalescing, timeout 10 s, UI shows stale badges with a spinner dot.
- **Agent + user write races**: save conflict protocol covers files; index races covered by `IndexLocked`; discard/switch refused while a turn runs.
- **Scope vs 3 sessions:** if short, cut in this order: hot-exit, Tests tab, agent gutter layer (keep the HEAD layer), hunk discard.

## 12. Open product questions (the Lead applies the recommendation)
1. **Gutter colour meaning.** The canvas shows one lane, green for added lines and amber for the current/changed line. Recommended: colour = origin (green = changed by an agent since the last turn started, amber = your uncommitted edits, red notch = deletion), kind shown on hover. Alternative: colour = kind (added/modified) and a small `review` dot for agent lines.
2. **Allow CC0-1.0 (`notify`) in `deny.toml`?** It would give instant file watching for the explorer and M6's index sync, and ARCHITECTURE already names `notify`; D35 avoided it. Recommended: no for M5 (poll), ask again at M6 when index sync needs sub-second latency.
3. **Do terminals outlive an idle daemon?** Recommended: a shell at a prompt does not keep the daemon alive (D41 still exits 10 min after the last client), a running command does and Quit asks first; scrollback therefore survives any UI restart while the daemon lives, not a daemon exit.

## 13. Next implementation step
S2 first: `forge-git` porcelain-v2 and unified-diff parsers with insta snapshots plus the fixture-repo helper, since badges, SCM, the gutter's HEAD layer and the agent layer all depend on `RepoStatus`/`repo_blob`; S1, S3 and S4 start in parallel worktrees.
