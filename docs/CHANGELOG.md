# Changelog

## 2026-12-03: M4–M6 real-executable checkpoint fix round
- A test agent drove the release `forge.exe` through M3–M6 twice (`docs/evidence/M6/exe-test/REPORT.md`, `run2/REPORT.md`, summary `docs/evidence/M6/checkpoint.txt`). Run 1 failed with five defects the headless tests had missed; run 2 passed (PASS+NOTES). Every defect is fixed with a test that failed before.
- IDE: Ctrl+S now saves (the handler was only in the editor widget's render path); open files are watched, so a clean buffer refreshes and a dirty one shows the conflict bar; gutter marks repaint after the debounced diff finishes (`dc5a0d6`).
- Terminal: the launcher's inherited `NO_COLOR`/colour policy no longer reaches the PTY shell, so `cargo build` prints green status text (`66fff1e`; test `cargo_build_output_has_colours`).
- Hydra: pair sessions now lead with the recipe's lead engine (before, "Opus leads Codex ×2" ran on codex) and are refused if that engine is not installed (`43e2363`); scoped Forge MCP tools are pre-approved per engine so heads can be created (codex per-tool `approval_mode`, opencode scoped `permissions`, claude scoped `--allowedTools`; no blanket approve) (`848f644`). Real run: a Claude lead spawned two codex heads with live cards, one was interrupted and resumed, the lead merged their work as uncommitted changes.
- Findings, not fixed: the head Diff button showed nothing after the heads had closed (fix in progress); a claude Ask costs about $0.18 whatever its length (the CLI's own reported cost); the test agent's terminal ran the user's `G:\rust` cargo once and touched `G:\rust\cargo\.global-cache` (Forge had been launched without its env; D40 keeps the user's CARGO_HOME for their own shells), and its `cargo init` under `G:\Forge\.tmp` added a member to Forge's `Cargo.toml` (reverted; an `exclude` for `.tmp` is being added).
- Whole workspace after the fixes: 616 passed, 16 skipped; clippy and fmt clean.

## 2026-12-03: M4–M6 independent review fixes
- One independent review found 14 defects; all are fixed, each with a test that failed before (`docs/evidence/M6/review.txt`). Hydra: head create is now transactional and a git error at turn end marks the head failed instead of leaving it Running; head worktree names no longer collide across leads; closing a head keeps a ref to its branch tip; the escape audit also watches `.git/info`, `config.worktree` and the main ref.
- IDE: Windows terminal shells are now created inside the kill-on-close job, so a grandchild spawned in the shell's first instant dies on close (D112); terminal IPC no longer blocks the async runtime; pasted text can no longer end a bracketed paste early; discard handles glob names and symlinked parents safely; hunk staging survives a user's diff config and CRLF/no-EOL files; files with mixed line endings open read-only and save keeps symlinks, hard links and permissions; Find no longer rescans every frame.
- Index: the installer's source override only works in test builds; the `.gitignore` update is atomic and respects negations.
- Whole workspace after the fixes: 600 passed, 16 skipped; clippy and fmt clean.

## 2026-12-03: M6 Code index + benchmark harness (built on Windows; CodeGraph never run here)
- `forge-index`: an `Index` trait with `NoIndex`, `CodeGraph` and a test `FakeIndex`; a pinned CodeGraph v1.6.7 installer that runs only on request into a folder you choose (sha256 and size in source, zip-slip-safe, a C: folder asks first); an indexing service (one job at a time across projects, debounced auto-sync from a stat fingerprint and turn/merge/rewind events, telemetry forced off, only an allow-list of CodeGraph subcommands, `.codegraph/` added to `.gitignore`).
- Agents get `codegraph_explore` through Forge's own MCP server on every turn (Plan and Ask too; it is read-only). With no index it answers with how to install one. Agents cannot install it over MCP. The turn capability is now `McpCap` with a scope, and Hydra tools are added only for a pair lead's Build turn.
- New: `forge index` CLI; `forge-bench` (fake engine by default, a real engine needs `--yes`, fake runs are labelled SYNTHETIC, a missing CodeGraph is skipped, never downloaded); index chip and install dialog in the status bar. IPC protocol 6.
- Proof: `index_stays_synced_after_edit`, `index_e2e_install_index_edit_explore`, `bench_none_vs_codegraph_on_two_repos_writes_report` (synthetic), installer tests against a local server. Evidence `docs/evidence/M6/`, screenshot `docs/screens/m6-index.png`. Open: real CodeGraph CLI behaviour, a real-engine benchmark, review results, macOS.

## 2026-12-03: M5 IDE mode (built on Windows; user sign-off pending)
- IDE shell with Explorer (gitignore dimming, git badges via the daemon, polled not watched), editor (rope buffer, virtual painter, tree-sitter highlighting, find/replace, conflict-safe save that keeps CRLF and BOM), change gutter (green = agent changed since the last turn, amber = your edits, red notch = deletion), source control (status, stage/unstage by hunk, discard with a safety ref, commit, branches), dev-server button, Explorer delete to `.forge/trash`.
- Terminal: daemon-owned PTYs (`portable-pty` + `alacritty_terminal`), no console window, the shell's whole tree killed on close, scrollback survives a UI restart while the daemon lives, an idle shell does not keep the daemon open. IPC protocol 4 (repo and terminal requests).
- Proof: a 50k-line file lays out at most 70 lines a frame; release headless p99 0.155 ms per scrolling frame (`editor_50k_frame_budget`); `staging_hunks_works_on_fixture_repo`; PTY round trip and reconnect tests. Evidence `docs/evidence/M5/`, screenshots `docs/screens/m5-ide-sample.png` and `m5-scm-sample.png`. Open: "terminal runs `cargo build` with colours" is not proven end to end (colour parsing and painting are tested from synthetic input; the manual real-PTY run only printed `cargo --version`), terminal frame and idle-CPU budgets are unmeasured, macOS.

## 2026-12-03: M4 Hydra (built on Windows; no real-engine run yet)
- Heads are child sessions run by the daemon's turn service, each in its own Job Object, so a head survives the lead's turn ending or being interrupted. An Edit head works in `<project>/.forge/worktrees/<name>` on its own branch; read-only heads run in the lead's checkout. The daemon commits a head's leftovers at every turn end.
- `forge mcp-serve`: our own small MCP server (same exe, hidden subcommand, stdio, turn-scoped capability) with `subagent_*` tools, attached per engine (claude `--mcp-config`, codex `-c mcp_servers.*`, opencode env config, the last one unverified). The lead cannot choose an engine: the user's pair does. Pairs come from built-in recipes with a hard `×N` cap.
- Merge applies `merge-base..tip` to the lead's working tree as uncommitted changes, all or nothing, idempotent; index, HEAD and branch stay untouched. A head finishing, failing, escaping or being merged queues a notice delivered on the lead's next prompt (the lead is never woken automatically).
- Sandbox: launch confinement plus an audit of sibling worktrees, `.git/hooks` and `.git/config` after each head turn. On Windows a write outside the worktree is detected and the head is marked escaped, not prevented by the OS.
- UI: live Heads panel, pair chip, head diff view. IPC protocol 3, then 5 after the acceptance tests found a nested serde tag collision in `Reply::Heads` that made clients drop the connection.
- Proof: `lead_spawns_two_heads_both_edit_and_merge_lands_both_diffs`, `interrupting_a_head_pauses_it_and_lead_gets_notice`, `head_cannot_write_outside_its_worktree` (real daemon, real `mcp-serve` child, fake engines). Evidence `docs/evidence/M4/`, screenshot `docs/screens/m4-heads-sample.png`. Open: a real-engine Hydra run, review results, macOS.

## 2026-12-03: M3 real-executable test round (fixes merged)
- Two runs of the release `forge.exe` on a scratch project (reports in `docs/evidence/M3/exe-test/`). Round 1 found five defects the headless tests missed, all fixed with tests: renaming a session froze the app (egui input-lock deadlock), the transcript was empty after a restart (history was never loaded on selection), an OS title bar showed above ours (frameless flag inverted), the engine picker was empty (the daemon's `Engines` reply was never stored), and a narrow window clipped content.
- Round 2 passed every step it could verify: one merged title bar, engine and effort pickers, rename, Ask with cost footer, Plan → Approve → codex Build with a checkpoint, Stop, Rewind restoring files with branch and index untouched, restart persistence, IDE switch. Not verified by automation: window drag, edge resize, the exact narrow size. Open: whether the Ask footer's `$0.2036` for a 475-token answer is claude's own reported cost or a unit bug.
- New rule (D111): a UI milestone gets a real-executable test round before it is called working. Also D109: parallel worktrees each build in their own target folder.

## 2026-12-03: M3 Agentic mode UI (built on Windows; user sign-off pending)
- The daemon now runs turns: start, interrupt and stream over IPC (protocol 2), one running turn per session, orphaned turns closed on daemon start, requests handled concurrently per connection. Build, Plan and Ask map to each engine's launch mode; Plan and Ask can never become Build. Model and effort values are validated at the IPC edge.
- Git checkpoints in hidden refs after each turn, with Rewind (files only; next prompt carries a note). Rewind is refused while any session in the project runs. Folders that are not git repos get no checkpoints.
- Store schema v2: turns, per-session settings and last-active time, resume tokens, last project.
- `forge-ui`: single frameless title bar, 3-pane shell, sessions sidebar, virtualized transcript (grouped tool calls, plan cards with Approve, markdown, tree-sitter code highlighting, Ask cost footer), composer with engine/model/effort/mode chips and Send/Stop, popups, rewind dialog. Inter Medium embedded.
- Proof: 10k-message transcript p99 508 µs of CPU frame time; `agentic_flow_with_fake_engine` end to end; evidence in `docs/evidence/M3/`. Workspace: 383 tests pass, 14 skipped; clippy and fmt clean. Open: user sign-off of the screens, Cursor Build mode (`--force`) needs a decision, macOS not compiled.

## 2026-12-03: M2 Engines (done on Windows)
- `forge-core::engine`: one event stream for every engine (session, text/thinking deltas and finals, tool calls, cumulative usage in microdollars, plan usage, errors, exactly one exit).
- `forge-engines`: finds `claude`, `codex`, `cursor-agent` and `opencode` and their versions; builds each engine's command line (read-only or build mode, model, effort, resume) without a shell and without bypass flags; parses each engine's stream; runs turns with idle/ceiling timeouts and interrupt.
- `forge-paths`: engine processes start inside a Windows Job Object (macOS: process group), so interrupting or ending a turn leaves no orphan processes; children never get a console window and no longer inherit a stale `PWD`.
- Optional Anthropic/OpenAI API-key backends and a loopback-only Ollama backend behind the same trait.
- Proven live on this PC: claude, codex and opencode run a turn and resume it; a shell command started by each engine has no visible console (`docs/evidence/M2/`). Cursor CLI is not installed. Security audit deferred by the user to the end of the app; macOS not compiled (D26).

## 2026-12-02: M1 Paths, storage, daemon (done on Windows, 2026-12-03)
- `forge-paths`: data folder from `--data-dir`, else `forge-data-dir.txt` next to the exe, else a native folder picker (a C: folder is confirmed once). `ProcessFence` (env + hidden console), project `.forge/` layout, `InstallMap` (`installs.json`), C: watch (library; no turn calls it yet).
- `forge-store` (SQLite, WAL, versioned migrations) and `forge-core` types; `forge-daemon` with token-checked IPC (named pipe / Unix socket), event hub with replay, single instance, 10 min idle exit.
- `forge` connects to or starts the daemon in the background. New: `forge daemon [--stop]`, `forge doctor`, hidden `forge ping`.
- Evidence: test list in `docs/ROADMAP.md` (M1) and `docs/evidence/M1/doctor.txt`. One security review, all findings fixed (D42): owner-only pipe and ipc folder, server check before the token is sent, pipe recovery, safe daemon restart/stop/reconnect, install-map containment. 184 affected tests pass. macOS code not compiled (D26).

## 2026-12-02: M0 Bootstrap (done on Windows)
- Cargo workspace with the 18 crates from `ARCHITECTURE.md`; toolchain pinned to 1.100.1 inside `G:\Forge\.toolchain`; `scripts/forge-env.ps1` and `.sh` set the env.
- `forge-paths`: `DataDir` from `--data-dir` only (no AppData). `forge-app` logs to stderr, plus a daily rolling file under `<data-dir>/logs` when a data dir is given.
- `forge-ui`: Forge Dark tokens in `theme.rs`, embedded Inter 400/600 and JetBrains Mono 400, 40 px title bar with the Code/SEO/Automations switch (labels only) and a disabled project menu placeholder.
- `forge` opens an egui/eframe window (wgpu: DX12 on Windows, Metal on macOS) with the logo and a dark native title bar; GUI subsystem on Windows; `--screenshot` mode for CI.
- `scripts/c-watch` snapshot/diff for the C: check; CI workflow for fmt, clippy, nextest and deny on Windows and macOS, plus a window proof.
- Local evidence in `docs/evidence/M0/` (checks, workspace, startup, C: snapshots). CI is manual-only by user decision (D26), so macOS is not yet proven.

## Unreleased
- Docs pack, agent team, canvases and logo added (design phase complete).
