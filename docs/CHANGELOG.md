# Changelog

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
