# Forge — roadmap

Estimates are in **5-hour Claude Code sessions** (the user's unit). Each milestone ends with its acceptance criteria checked off, CI green on Windows and macOS, and a short note in `docs/CHANGELOG.md`. Do one milestone at a time; ask the user to try it before starting the next one.

Status: ☐ not started · ◐ in progress · ☑ done

| # | Milestone | Sessions | Status |
|---|---|---|---|
| M0 | Bootstrap | 1 | ☐ |
| M1 | Paths, storage, daemon | 2 | ☐ |
| M2 | Engines | 2 | ☐ |
| M3 | Agentic mode UI | 3 | ☐ |
| M4 | Hydra (heads, worktrees, merge) | 3 | ☐ |
| M5 | IDE mode | 3 | ☐ |
| M6 | Code index + benchmark harness | 2 | ☐ |
| M7 | Agent browser | 2 | ☐ |
| M8 | Settings, themes, MCP manager, Planner | 2 | ☐ |
| M9 | Artifacts (live canvas) | 3 | ☐ |
| M10 | Evidence + REA | 2 | ☐ |
| M11 | SEO app | 3 | ☐ |
| M12 | Automations | 3 | ☐ |
| M13 | Remote access + phone UI | 2 | ☐ |
| M14 | Packaging, updates, doctor | 1 | ☐ |
| M15 | Emulators (Android; iOS on macOS) | 2 | ☐ |
| M16 | 3D LOD index + benchmark vs CodeGraph | 3–4 | ☐ |
| | **Total** | **≈ 39** | |

Dogfooding: from M4 on, use Forge to build Forge where it helps.

---

### M0 — Bootstrap
- Rust installed **inside** `G:\Forge\.toolchain` (`rustup-init --no-modify-path`, `RUSTUP_HOME`/`CARGO_HOME` from `.claude/settings.json`). If MSVC Build Tools are missing, stop and ask the user (`docs/LOCAL-FIRST.md`).
- Cargo workspace with all crates from `docs/ARCHITECTURE.md` as empty shells; `rust-toolchain.toml` honoured.
- `cargo fmt`, `clippy -D warnings`, `cargo-nextest` (installed into `.toolchain`), `deny.toml` (licences: allow MIT/Apache-2.0/BSD/ISC/Zlib/MPL-2.0; deny copyleft for linked code).
- GitHub Actions CI: fmt, clippy, nextest on `windows-latest` + `macos-latest`; cache `target`.
- `forge-app` opens an egui window with the title bar (logo from `design/logo/`, app switch, placeholder project menu) and the **Forge Dark** theme tokens from `docs/DESIGN.md`. Window icon = `design/logo/forge.ico` / PNGs.
- `tracing` to a rolling file in a data folder passed by flag (no AppData).
**Accept:** `cargo run -p forge-app` shows the window with logo on both OSes in CI artefacts; CI green; nothing created outside `G:\Forge` (checked with a before/after listing of `%LocalAppData%`, `%AppData%`, `%UserProfile%`).

### M1 — Paths, storage, daemon
- `forge-paths`: data folder (asked on first run, stored in a tiny pointer file next to the exe), project `.forge/` layout, `ProcessFence`, `InstallMap`, C:/home watch.
- `forge-store` (`Store` trait + SQLite/rusqlite, migrations, WAL). `forge-core` types. `forge-daemon` with IPC (named pipe / Unix socket + token), event hub with replay, single instance.
- `forge doctor` (paths, IPC, store).
**Accept:** unit + integration tests for fence env, install map, C: watch (temp dirs), store migrations; UI ↔ daemon round-trip test; daemon survives UI restart.

### M2 — Engines
- Detect `claude`, `codex`, `cursor-agent`, `opencode` (+ versions) like TreeBoss; registry builds argv/env; NDJSON stream parsers per engine; resume; interrupt (process group / job object); idle + ceiling timeouts; usage/cost capture; plan-usage readers where the CLI exposes them.
- Optional API-key and Ollama backends behind the same trait (for cheap jobs).
**Accept:** recorded-stream fixtures per engine parse into identical event sequences (insta snapshots); a live smoke test (`--ignored`) runs a trivial prompt on each installed engine; interrupt leaves no orphan processes (test).

### M3 — Agentic mode UI (`design/canvases/Main.dc.html`)
- Sessions sidebar (current project only), transcript with grouped tool calls, plan cards, checkpoint + rewind, composer exactly as specified (status slot, chips, `+`, engine/pair chip, effort, agent, Build|Plan|Ask, context ring, Send/Stop), Ask mode (read-only, cheap model, cost footer).
- Virtualized transcript; markdown rendering; code blocks with highlighting.
**Accept:** visual match to the canvas reviewed by `ui-builder` + user screenshot sign-off; 10k-message transcript scrolls at 60 fps; Build/Plan/Ask enforced per engine (tests).

### M4 — Hydra
- Pairs + recipes, roles library, MCP `subagent_*` tools via `forge mcp-serve`, per-head worktrees, merge as uncommitted changes, Heads panel live windows (thinking + tools stream, Interrupt/Message/Diff/Open).
**Accept:** end-to-end test with a fake engine: lead spawns 2 heads, both edit, merge lands both diffs; interrupting a head pauses it and the lead receives a notice; no head can write outside its worktree (test).

### M5 — IDE mode (`IDE.dc.html`)
- Explorer with git badges, editor (tree-sitter highlighting, change gutter incl. "agent changed" marks, find/replace, conflict-safe save), terminal (portable-pty + VT parser, scrollback survives UI restart), source control panel (stage/unstage/commit/branches), Agent | Heads right panel.
**Accept:** open a 50k-line file smoothly; terminal runs `cargo build` with colours; staging hunks works (tests on a fixture repo).

### M6 — Code index + benchmark harness
- `Index` trait; CodeGraph backend: install on request into the chosen folder, auto-index repos without an index (one at a time, `.codegraph/` added to `.gitignore`), auto-sync on file changes (debounced), telemetry off. Agents get `codegraph_explore`.
- `forge-bench` harness per `docs/BENCHMARK.md` (runs headless engines on task sets, records tokens/tool calls/time/cost/correctness).
**Accept:** index stays synced after edits (test); bench runs the "none vs CodeGraph" baseline on two repos and writes a report.

### M7 — Agent browser (`Browser.dc.html`)
- Chrome for Testing fetched only on request (to the chosen folder); CDP via `chromey`; screencast into an egui texture; Take over (input forwarding); Pause/Stop; device presets; one tab per agent + My tabs; steps log; steer box; console/network panels; Vault sign-ins injected without exposing values.
**Accept:** < 100 ms input latency locally; switching presets < 100 ms; agent steps recorded; tests against a local fixture site.

### M8 — Settings, themes, MCP manager, Planner
- Settings pages per `docs/PRODUCT.md` §11. Zed theme JSON + icon-theme import (search the Zed store on request), installed list with live preview (`SettingsAppearance.dc.html`). MCP: install-from-list + manual JSON + Test. Skills and agent roles editors. Planner board (`Planner.dc.html`).
**Accept:** import 3 real Zed themes and apply live; add an MCP server both ways and see it offered to the next turn.

### M9 — Artifacts (`Artifacts.dc.html`)
- Canvas format (index JSON + HTML artboards), `wry` host with pan/zoom/artboards/layers/comments/play, MCP tools (`canvas_tree`, `canvas_patch`, `canvas_insert_blocks`, `canvas_guide`), live reload per artboard, export (HTML/PNG/PDF), hand-off to IDE, token cost per edit.
**Accept:** an agent changes a headline on two artboards with < 2k tokens (measured); hand edits and agent edits never clobber each other (test).

### M10 — Evidence + REA (`Evidence.dc.html`)
- Investigations/captures/notes/findings, auto kind detection, runs as sessions, REA MCP (pinned `rea-agents`), readiness checks with install help (user-chosen location), Build selected brief.
**Accept:** capture a fixture site; save an REA result for a sample binary when REA is ready; findings status flow tested.

### M11 — SEO app (`SEO.dc.html`)
- Sites (link to project), crawler + audit checks, PageSpeed, keyword rank tracking, reports; optional Search Console/GA4 via the user's own OAuth client; fixes as branches in the linked repo.
**Accept:** full audit of a local fixture site with correct findings; no network call without a configured source.

### M12 — Automations (`Automations.dc.html`)
- Workflow YAML schema + validator, runner, triggers (manual, schedule, git, SEO events, local webhook), step executors (script, agent, gate, git, deploy via SSH/command, browser smoke test, SEO), declared permissions, runs history, "describe a workflow" → agent drafts YAML.
**Accept:** the Release-to-production example runs end to end against a local fake server with rollback on a failing smoke test.

### M13 — Remote access + phone UI (`SettingsRemote.dc.html`, `Phone.dc.html`)
- Off/LAN/Tailscale, bound to one interface only, host allow-list, QR pairing (one-time, short-lived, rate-limited), device tokens (hashed, expiring, revocable), default-deny route policy, phone web UI.
**Accept:** `security-auditor` sign-off; tests for every denied route; pairing rate limits.

### M14 — Packaging, updates, doctor
- Velopack: Windows Setup with `--installto` and MSI with folder picker; macOS `.app` + `.dmg` (unsigned OK). Update check only when enabled. `forge doctor` full report. Crash handler writing a report to the data folder.
**Accept:** fresh install on a clean Windows VM writes nothing to C: beyond the documented exceptions (listing diff attached).

### M15 — Emulators
- Android: emulator over gRPC inside a panel, scrcpy for devices, SDK/AVD in the chosen folder. iOS (macOS only): simctl + idb panel.
**Accept:** boot an AVD, stream it at ≥ 30 fps, tap/type works; iOS on the macOS CI runner smoke test.

### M16 — 3D LOD index
- See `docs/INDEX-3D.md`. Prototype as `index3d` backend, then the full benchmark (`docs/BENCHMARK.md`).
**Accept:** report comparing none / CodeGraph / 3D; switch the default only if 3D wins on tokens and time with correctness ≥ CodeGraph.
