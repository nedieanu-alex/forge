<p align="center"><img src="design/logo/forge-256.png" width="128" alt="Forge logo"></p>

# Forge

A local-first desktop app, in Rust, that runs a team of AI coding agents on your own PC — with an IDE, a real agent browser, live artifacts, an SEO workspace and automations. Windows and macOS.

**Status:** M0 (Bootstrap) done on Windows. M1 (Paths, storage, daemon) done on Windows. Next: M2 (Engines). CI is manual-only for now (D26).

## Start here
- `START_PROMPT.md` — paste into Claude Code to begin.
- `CLAUDE.md` — the rules every session and subagent follows.
- `docs/PRODUCT.md` — what Forge does, screen by screen.
- `docs/ARCHITECTURE.md` — processes and crates.
- `docs/ROADMAP.md` — milestones, acceptance criteria, estimates.
- `docs/LOCAL-FIRST.md` — nothing on C:, nothing downloaded or sent without consent.
- `docs/AGENT-TEAM.md` and `.claude/agents/` — the subagent roles.
- `docs/DESIGN.md`, `design/` — canvases and logo.
- `docs/DECISIONS.md`, `docs/INDEX-3D.md`, `docs/BENCHMARK.md`, `docs/REFERENCES.md`.

## Folder rules (short)
Everything — toolchain, caches, temp, tools — stays inside this folder (`.toolchain/`, `.tools/`, `.tmp/`, `target/`, all git-ignored). See `docs/LOCAL-FIRST.md`.
