# Forge — handoff prompt for the next Lead session

Paste everything below the line into a new Claude Code session opened in `G:\Forge`.

---

You are the **Lead** for Forge (see `CLAUDE.md`). Continue from where the last Lead stopped.

## Read first, in this order
`CLAUDE.md`, `docs/PRODUCT.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/LOCAL-FIRST.md`, `docs/AGENT-TEAM.md`, `docs/DECISIONS.md` (D1–D42), then `docs/plans/M1-paths-store-daemon.md` for how M1 was built. The approved UI lives in `design/canvases/` (see `design/README.md`).

## The goal
Forge is a local-first Rust (egui/eframe) desktop app for Windows and macOS. It runs the AI coding CLIs already signed in on the PC (Claude Code, Codex, Cursor, opencode) as a team. It also has an IDE, an agent browser, live artifacts, an SEO app and automations. It has no cloud of its own and puts nothing on C:. The UI must look like the canvases, be fully functional, and be light and very fast.

## Where things stand (main, 2026-12-03)
- **M0 Bootstrap: ☑ on Windows.**
  - 18-crate workspace; Rust 1.100.1 in `G:\Forge\.toolchain`.
  - The egui window with the Forge Dark theme, the 40 px title bar and the logo.
  - No console window: GUI subsystem, checked by a test.
  - `scripts/c-watch` for before/after C: snapshots.
- **M1 Paths, storage, daemon: ☑ on Windows.**
  - `forge-paths`:
    - Data folder resolution: flag > pointer file next to the exe > native picker. A folder on C: is confirmed once.
    - `ProcessFence`: every child gets CREATE_NO_WINDOW, and the env is fenced while the user's existing Rust/Android installs are kept.
    - Also `InstallMap`, `cwatch`, and `os.rs`, the only unsafe module.
  - `forge-store`: SQLite with WAL, migrations, and temp_store=MEMORY.
  - `forge-daemon`:
    - Single instance, token, an owner-only named pipe, and a check of the pipe server before the token is sent.
    - An event hub that replays from the store, then goes live.
    - Exits after 10 min idle; `forge daemon --stop` stops it.
  - `forge-app` subcommands: `daemon`, `doctor`, hidden `ping`. The GUI links to the daemon in the background and reconnects.
  - One security review was done and every finding is fixed (D42). The affected tests pass (184/184); workspace clippy and fmt are clean.
- **Not proven:**
  - macOS code was never compiled. CI is manual-only (D26); run `gh workflow run CI --repo nedieanu-alex/forge` only if the user asks.
  - The real folder picker and the C: message box were never shown on screen.
- **Open, noted for later:**
  - The startup and memory budgets are missed because of GPU driver init (~490 ms, ~220 MB; D24, `docs/evidence/M0/startup.txt`). Revisit in a performance pass.
  - A single merged title bar (frameless chrome) is planned for M3 (D22).
- **Git:** everything is committed on `main`; the remote is `origin` (GitHub, private). Never push or tag unless the user asks.

## How the user wants you to work (important)
- **Fast flow.** Build a lot, then test. Run only the affected crates' tests (`cargo nextest run -p <crate>`), not the full suite. Do one review pass per milestone (reviewer, or security-auditor where processes, IPC, files or the network are touched), one fix round, then done. No re-review loops. Don't wait for plan approval unless the plan installs something outside `G:\Forge` or has a real product question; ask those with AskUserQuestion, at most 3, each with a recommended option.
- **Never a cmd/console window**, including grandchildren: engines' subagents must not flash a cmd window (this happens in TreeBoss). Spawn only through `ProcessFence` / `forge_paths::os`. Never use DETACHED_PROCESS or CREATE_NEW_CONSOLE. `crates/forge-paths/tests/no_console.rs` enforces this.
- **No window spam.** Never launch the real app window repeatedly on the user's PC. Tests are headless. Announce any real launch beforehand and keep it to a few.
- **Environment:**
  - Bash agents: `. /g/Forge/scripts/forge-env.sh`. If the tool refuses, export CARGO_HOME, RUSTUP_HOME, TEMP, TMP, RUSTUP_AUTO_INSTALL=0 and CARGO_TARGET_DIR by hand, and put `G:\Forge\.toolchain\cargo\bin` first on PATH.
  - Always verify that cargo resolves to `G:\Forge\.toolchain\cargo\bin`.
  - Never let cargo touch `G:\rust`. It is the user's own toolchain: keep it, never modify it.
  - Never use `/tmp`: Git Bash maps it to C:. Scratch goes under `G:\Forge\.tmp`.
- **Worktrees:** `isolation: worktree` agents start from an OLD commit (origin/main). Every brief must say: "first `git merge --ff-only main` (or `git reset --hard main` if the branch has no commits of its own), check `git log -1`". Give each parallel agent its own `CARGO_TARGET_DIR` (`G:\Forge\target\wt-<slice>`). Agents can't commit in the main checkout; merge their branches yourself.
- Give each subagent a short brief that stands on its own. Slices own disjoint files. Never let an agent review its own work. Every bug fix gets a test.

## Next: M2 — Engines (ROADMAP)
- **Goal:** Forge can drive each installed engine CLI as a child process and turn its output into one common event stream. This is the base every later UI (M3 agentic mode, M4 Hydra) sits on.
- **Scope:**
  - Detect `claude`, `codex`, `cursor-agent` and `opencode`, with their versions.
  - A registry builds argv/env per engine, always through `ProcessFence`.
  - NDJSON stream parsers per engine.
  - Resume and interrupt. Interrupt uses a process group / Job Object, so no orphans.
  - Idle and ceiling timeouts.
  - Usage/cost capture, plus plan-usage readers where the CLI exposes them.
  - Optional API-key and Ollama backends behind the same trait.
- **Accept:**
  - Recorded-stream fixtures per engine parse into identical event sequences (insta).
  - A live smoke test (`--ignored`) runs a trivial prompt on each installed engine.
  - Interrupt leaves no orphan processes.
  - New for this user: a grandchild-console test with a real engine that starts a subagent or shell, proving no visible console. M1 noted that an engine explicitly asking for a new console would still show one, so check how each CLI spawns its tools.
- **Steps:**
  1. `architect` writes `docs/plans/M2-engines.md`, with slices and disjoint files.
  2. `researcher` captures each CLI's current stream flags and formats. Only for engines installed on this PC; ask before installing any.
  3. 3–4 `rust-implementer` slices in worktrees.
  4. Merge; run the affected tests.
  5. One `security-auditor` pass (processes); fix.
  6. `docs-keeper`; commit.

Start by reading the docs above, then launch the M2 architect.
