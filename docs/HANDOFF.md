# Forge — handoff prompt for the next Lead session

Paste everything below the line into a new Claude Code session opened in `G:\Forge`.

---

You are the **Lead** for Forge (see `CLAUDE.md`). Continue from where the last Lead stopped.

## Read first, in this order
`CLAUDE.md`, `docs/PRODUCT.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/LOCAL-FIRST.md`, `docs/AGENT-TEAM.md`, `docs/DECISIONS.md` (D1–D62), then `docs/plans/M2-engines.md` for how the engine layer was built. The approved UI lives in `design/canvases/` (see `design/README.md`).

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
- **M2 Engines: ☑ on Windows** (plan `docs/plans/M2-engines.md`, CLI notes `docs/plans/M2-engine-cli-notes.md`, D43–D62, evidence in ROADMAP and `docs/evidence/M2/`).
  - `forge-core::engine`: the common `EngineEvent` stream. `forge-engines`: detection, `CliRegistry` (ReadOnly/Build mode, model, effort, resume per engine; no bypass flags), per-engine parsers, `ProcessRunner` (timeouts, interrupt), `CliBackend`, API-key and loopback Ollama backends.
  - `forge-paths/src/os.rs`: `spawn_in_process_tree` (Windows Job Object from creation; macOS process group). A turn owns its tree.
  - Live on this PC: claude 2.1.280, codex 0.165.0, opencode 2.2.5 run and resume a turn; their shell tools' children have no console. Cursor CLI is not installed (its parser and fixture follow the vendor docs, unverified).
  - The user skipped the M2 security audit; one audit is planned when the app is finished.
- **Not proven:**
  - macOS code was never compiled. CI is manual-only (D26); run `gh workflow run CI --repo nedieanu-alex/forge` only if the user asks.
  - The real folder picker and the C: message box were never shown on screen.
- **Open, noted for later:**
  - macOS: the fence redirects `XDG_DATA_HOME`/`XDG_CONFIG_HOME`, where opencode keeps its sign-in; check before macOS work. `ProcessFence::command()` (std path, used for version probes) still passes `PWD` through; only `spawn_in_process_tree` drops it (D62).
  - The runner's internal event queue is unbounded between the supervisor and the public channel; fine for M2, revisit if a consumer can stall for long.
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

## Next: M3 — Agentic mode UI (ROADMAP, `design/canvases/Main.dc.html`)
- **Goal:** the first real screen: sessions sidebar, transcript, composer, driving real engine turns through the M2 `EngineBackend` via the daemon.
- **Scope (ROADMAP M3):** sessions sidebar (current project only); virtualized transcript with grouped tool calls, plan cards, markdown and highlighted code blocks; checkpoint + rewind; the composer exactly as the canvas (status slot, chips, `+`, engine/pair chip, effort, agent, Build|Plan|Ask, context ring, Send/Stop); Ask mode (read-only, cheap model, cost footer). The single merged title bar (frameless chrome, D22) is planned here.
- **Engine side to add first:** daemon IPC requests to start/interrupt a turn and stream `EngineEvent`s to the hub (D57 left this to M3), one `BusyCounter` guard per running turn, Build/Plan/Ask mapped onto `TurnMode` + per-engine flags.
- **Accept:** visual match to the canvas (user screenshot sign-off); 10k-message transcript at 60 fps; Build/Plan/Ask enforced per engine (tests).
- **Design:** the canvases in `design/canvases/` are already approved; build to them. A change to what they show needs a canvas update and the user's approval first.
- **Hydra note (2026-12-03):** Hydra/Devin heads were killed every time the user sent a message while they worked, and the user then asked the Lead to code directly. Ask the user how they want the work run before spawning heads.

Start by reading the docs above and `design/canvases/Main.dc.html`, then plan M3.
