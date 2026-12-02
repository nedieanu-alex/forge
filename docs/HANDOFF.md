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
- **Fast flow.** Build a lot, then test. Run only the affected crates' tests (`cargo nextest run -p <crate>`), not the full suite. At most one `reviewer` pass per milestone, one fix round, then done. No re-review loops. **No per-milestone security audit** (user, 2026-12-03): one full audit when the app is finished (see "What's left"). Real security bugs found along the way are still fixed, each with a test. Don't wait for plan approval unless the plan installs something outside `G:\Forge` or has a real product question; ask those with AskUserQuestion, at most 3, each with a recommended option.
- **Never a cmd/console window**, including grandchildren: engines' subagents must not flash a cmd window (this happens in TreeBoss). Spawn only through `ProcessFence` / `forge_paths::os`. Never use DETACHED_PROCESS or CREATE_NEW_CONSOLE. `crates/forge-paths/tests/no_console.rs` enforces this.
- **No window spam.** Never launch the real app window repeatedly on the user's PC. Tests are headless. Announce any real launch beforehand and keep it to a few.
- **Environment:**
  - Bash agents: `. /g/Forge/scripts/forge-env.sh`. If the tool refuses, export CARGO_HOME, RUSTUP_HOME, TEMP, TMP, RUSTUP_AUTO_INSTALL=0 and CARGO_TARGET_DIR by hand, and put `G:\Forge\.toolchain\cargo\bin` first on PATH.
  - Always verify that cargo resolves to `G:\Forge\.toolchain\cargo\bin`.
  - Never let cargo touch `G:\rust`. It is the user's own toolchain: keep it, never modify it.
  - Never use `/tmp`: Git Bash maps it to C:. Scratch goes under `G:\Forge\.tmp`.
- **Worktrees:** `isolation: worktree` agents start from an OLD commit (origin/main). Every brief must say: "first `git merge --ff-only main` (or `git reset --hard main` if the branch has no commits of its own), check `git log -1`". Give each parallel agent its own `CARGO_TARGET_DIR` (`G:\Forge\target\wt-<slice>`). Agents can't commit in the main checkout; merge their branches yourself.
- Give each subagent a short brief that stands on its own. Slices own disjoint files. Never let an agent review its own work. Every bug fix gets a test.

- **Who writes the code:** Hydra/Devin heads were killed every time the user sent a message while they worked (2026-12-03), and the user then asked the Lead to code directly. Ask the user once, at the start, how they want the work run (Lead codes directly, Claude Code subagents in worktrees, or Hydra heads). Whatever runs it: commit as soon as a slice is green.
- **Design:** the canvases in `design/canvases/` are approved; build every screen to them. Anything a canvas does not show (or a change to what it shows) needs a canvas board first and the user's approval (user's global rule).

## What's left until the app is finished
Work through the ROADMAP in order, **one milestone at a time**: plan (`docs/plans/Mx-*.md`), build in slices, affected tests + fmt + workspace clippy, check off the acceptance criteria with evidence in ROADMAP + `docs/evidence/Mx/`, decisions in `DECISIONS.md`, a CHANGELOG entry, commit. Then **stop and ask the user to try it** before starting the next milestone (ROADMAP rule). Keep this file's "Where things stand" current at every milestone end.

1. **M3 — Agentic mode UI** (`Main.dc.html`, 3 sessions). First the engine side: daemon IPC to start/interrupt a turn and stream `EngineEvent`s into the hub (D57), one `BusyCounter` guard per running turn, Build/Plan/Ask mapped onto `TurnMode` + per-engine flags. Then the screen: sessions sidebar (current project), virtualized transcript (grouped tool calls, plan cards, markdown, highlighted code), checkpoint + rewind, the composer exactly as the canvas, Ask mode with cost footer, and the single merged title bar (frameless chrome, D22). Accept: canvas match with user screenshot sign-off; 10k messages at 60 fps; Build/Plan/Ask enforced per engine (tests).
2. **M4 — Hydra** (3). Pairs, recipes, roles, `forge mcp-serve` with `subagent_*` tools, per-head worktrees, merge as uncommitted changes, Heads panel. Lessons from using a Hydra on this project: a head must survive the lead's turn being interrupted, heads commit early, and merge must work when a head already merged main. Accept per ROADMAP (fake-engine end-to-end test, no head writes outside its worktree). From here on, dogfood Forge where it helps.
3. **M5 — IDE mode** (`IDE.dc.html`, 3). Explorer with git badges, tree-sitter editor, terminal (ConPTY only here, D31), source control, Agent | Heads panel.
4. **M6 — Code index + benchmark** (2). CodeGraph is a download: install only on request, into a folder the user picks (ask). `forge-bench` per `docs/BENCHMARK.md`.
5. **M7 — Agent browser** (`Browser.dc.html`, 2). Chrome for Testing only on request, to a folder the user picks; CDP via `chromey`.
6. **M8 — Settings, themes, MCP manager, Planner** (`SettingsAppearance.dc.html`, `Planner.dc.html`, 2). Settings pages for anything without a canvas need a canvas first.
7. **M9 — Artifacts** (`Artifacts.dc.html`, 3). `wry` host, canvas MCP tools, token cost per edit. Write our own code (CLAUDE.md rule 5: no code from Anthropic's artifact canvas).
8. **M10 — Evidence + REA** (`Evidence.dc.html`, 2). REA installed only on request, user-chosen folder.
9. **M11 — SEO app** (`SEO.dc.html`, 3). Search Console/GA4 only through the user's own OAuth client; no network call without a configured source.
10. **M12 — Automations** (`Automations.dc.html`, 3). Release-to-production example end to end against a local fake server.
11. **M13 — Remote access + phone UI** (`SettingsRemote.dc.html`, `Phone.dc.html`, 2). Off by default, one interface, QR pairing, default-deny routes. Its "security-auditor sign-off" moves into the final audit below.
12. **M15 — Emulators** (2). Android SDK/AVD only in the chosen folder (ask before installing); iOS needs a Mac (macOS CI runner).
13. **M16 — 3D LOD index** (3–4). Per `docs/INDEX-3D.md`; switch the default index only if it wins.
14. **Finish line, before packaging:**
    - **One full security audit** of the whole app (processes and Job Objects, IPC, MCP server, Vault, browser sign-ins, automations with deploy keys, remote access/pairing, network consent), one fix round, each fix with a test.
    - **macOS proof:** run the manual CI (`gh workflow run CI --repo nedieanu-alex/forge`, D26) after asking the user; fix macOS compile/test failures. Check the open macOS item above (opencode sign-in under redirected XDG folders).
    - **Performance pass:** the startup/memory budgets (D24), transcript and list virtualization, idle CPU ≈ 0.
    - **Cursor CLI:** if the user installs `cursor-agent`, record real fixtures and verify its parser and its Build-mode `--force` (D61).
15. **M14 — Packaging, updates, doctor** (1), last. Velopack Windows Setup/MSI with folder choice, macOS `.app` + `.dmg`; update check only when enabled; crash reports into the data folder. Accept: a fresh install on a clean Windows VM writes nothing to C: beyond the documented exceptions (the user provides the VM).

**Needs the user along the way:** where to install each optional tool (CodeGraph, Chrome for Testing, REA, Android SDK); their own Google OAuth client (M11); a Tailscale setup to test (M13); a clean Windows VM (M14); a Mac or the macOS CI run (M15, macOS proof); screenshot sign-off for every screen.

Start by reading the docs above and `design/canvases/Main.dc.html`, ask the user how they want the work run, then plan M3.
