# Forge — rules for every session and every subagent

Forge is a local-first desktop app, written in Rust, that runs AI coding agents (Claude Code, Codex, Cursor…) as a team, with an IDE, an agent browser, live artifacts, an SEO app and automations. It runs on Windows and macOS.

Read these first, in this order, before any work: `docs/PRODUCT.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/LOCAL-FIRST.md`, `docs/AGENT-TEAM.md`. The approved UI is in `design/canvases/` (see `design/README.md`).

## Hard rules (never break these)

1. **Nothing on C: unless the user chose it.** Every tool, toolchain, cache, temp file, download, browser profile and setting Forge (or any agent building Forge) creates goes inside the working folder (`G:\Forge` while building; the project folder or the user's chosen Forge data folder when the app runs). If something must live outside a project (Node on a new PC, Visual Studio Build Tools, Ghidra), **stop and ask the user where to install it**. Full policy: `docs/LOCAL-FIRST.md`.
2. **Local-first, no cloud of our own.** No Forge accounts, servers, relays or telemetry. Engines are the CLIs already installed and signed in on the PC. API keys are used only if the user adds them. Network calls happen only for what the user turned on.
3. **Nothing is downloaded by default** except what the app needs to start. Optional tools (CodeGraph, ripgrep, Chrome for Testing, REA, Android SDK…) are installed only from Settings or when the user asks the agent. Update checks run only when "Check for updates" is enabled.
4. **Full Rust.** UI is **egui/eframe**. The only non-Rust runtimes allowed are ones that render other people's content: the system web view (via `wry`) for the artifacts canvas and previews, and Chrome for Testing (via CDP) for the agent browser. No Electron, no Node in the app itself.
5. **Write our own code.** Do not copy code from TreeBoss (PolyForm Shield licence), Strux, Specframe, or Anthropic's artifact canvas. Studying behaviour and docs is fine; copying source is not. MIT/Apache crates and tools (REA, CodeGraph, chromey, velopack…) are fine — keep their licences and notices.
6. **Small edits.** Change files with targeted edits, never by rewriting whole files or via scripts that regenerate them. Never re-type a file from memory.
7. **Done means proven.** A task is done only when `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo nextest run --workspace` pass, and the milestone's acceptance criteria in `docs/ROADMAP.md` are checked off with evidence (test names, command output, or a screenshot for UI).
8. **Every bug fix adds a test** that failed before the fix.
9. **Windows and macOS both.** No platform-specific code without a `#[cfg]` twin or a documented reason. The CI workflow (`windows-latest` + `macos-latest`) is manual-only for now (D26); run it when macOS proof is needed.
10. **Secrets never leave the Vault.** No secret in logs, prompts, URLs, test fixtures or commits.
11. **Agents first.** A feature is done only when an agent can use it through the catalogue (`forge-core::surface`, the five entry tools) with tests: its actions, readable state and events, a permission class on every action, named controls with the dangerous ones protected, errors that say what to do next, and a token budget. No feature adds its own top-level agent tools. Plan: `docs/plans/agent-native.md`.

## How we work

- The main session is the **Lead** (Claude Opus 5.5, effort high). It plans, splits work, delegates to the subagents in `.claude/agents/`, reviews, and merges. It does not write large features itself.
- One milestone at a time, from `docs/ROADMAP.md`. Start a milestone with the `architect` subagent's plan, then implement in parallel slices with `isolation: worktree`, then `test-engineer`, then an independent `reviewer` (and `security-auditor` where the milestone touches processes, network, files outside the project, the Vault or remote access), then merge.
- Keep `docs/` true: when a decision changes, update `docs/DECISIONS.md` in the same change.
- Commit small, with clear messages. Never push or tag without the user asking.
- When unsure about a product decision, ask the user — don't guess.

## Workspace conventions

- Cargo workspace, crates under `crates/`, app binary in `crates/forge-app`. Edition 2024, MSRV = the toolchain in `rust-toolchain.toml`.
- Errors: `thiserror` in libraries, `anyhow` only at the binary edge. No `unwrap()`/`expect()` outside tests and `main` setup.
- Async: `tokio`. Logging: `tracing` to a rolling file in the Forge data folder.
- Tests: `cargo nextest`; snapshot tests with `insta` where output is text/JSON.
- Paths: all paths come from the `forge-paths` crate (see `docs/LOCAL-FIRST.md`). No crate builds an OS home/AppData path itself.
