# Changelog

## 2026-12-02: M0 Bootstrap (done on Windows)
- Cargo workspace with the 18 crates from `ARCHITECTURE.md`; toolchain pinned to 1.100.1 inside `G:\Forge\.toolchain`; `scripts/forge-env.ps1` and `.sh` set the env.
- `forge-paths`: `DataDir` from `--data-dir` only (no AppData). `forge-app` logs to stderr, plus a daily rolling file under `<data-dir>/logs` when a data dir is given.
- `forge-ui`: Forge Dark tokens in `theme.rs`, embedded Inter 400/600 and JetBrains Mono 400, 40 px title bar with the Code/SEO/Automations switch (labels only) and a disabled project menu placeholder.
- `forge` opens an egui/eframe window (wgpu: DX12 on Windows, Metal on macOS) with the logo and a dark native title bar; GUI subsystem on Windows; `--screenshot` mode for CI.
- `scripts/c-watch` snapshot/diff for the C: check; CI workflow for fmt, clippy, nextest and deny on Windows and macOS, plus a window proof.
- Local evidence in `docs/evidence/M0/` (checks, workspace, startup, C: snapshots). CI is manual-only by user decision (D26), so macOS is not yet proven.

## Unreleased
- Docs pack, agent team, canvases and logo added (design phase complete).
