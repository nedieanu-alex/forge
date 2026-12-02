<p align="center"><img src="design/logo/forge-256.png" width="128" alt="Forge logo"></p>

# Forge

A local-first desktop app, in Rust, that runs a team of AI coding agents on your own PC — with an IDE, a real agent browser, live artifacts, an SEO workspace and automations. Windows and macOS.

**Status:** design phase complete; build starts at milestone M0.

## Start here
- **First:** rename `_claude` to `.claude` (see `START_PROMPT.md` step 0).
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
