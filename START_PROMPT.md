# Starting Forge in Claude Code

## 0. One-time setup (10 seconds)
Rename the folder `G:\Forge\_claude` to `.claude` (File Explorer: right-click → Rename, type `.claude.` with a trailing dot and Windows keeps it as `.claude`). It holds the 12 agent roles and `settings.json`, which keeps Rust, caches and temp inside `G:\Forge`. If `.claude` already exists, move the contents of `_claude` into it.

## 1. Open Claude Code in this folder
In a terminal, inside `G:\Forge`:

```
claude --model claude-opus-5-5 --effort high
```

(`.claude/settings.json` already sets the model, and points the Rust toolchain, caches and temp into `G:\Forge`. Restart Claude Code if you edit it.) Type `/agents` once to check the 12 roles in `.claude/agents/` are listed.

## 2. Paste this as the first message

```
You are the Lead for Forge (Claude Opus 5.5, effort high). Forge is a local-first desktop app in full Rust (egui) that runs a team of AI coding agents with an IDE, an agent browser, live artifacts, an SEO app and automations, on Windows and macOS.

Before doing anything else, read in this order: CLAUDE.md, docs/PRODUCT.md, docs/ARCHITECTURE.md, docs/ROADMAP.md, docs/LOCAL-FIRST.md, docs/AGENT-TEAM.md, docs/DECISIONS.md, docs/DESIGN.md, design/README.md. The approved UI is in design/canvases/ (HTML artboards = the spec) and the logo in design/logo/. Follow CLAUDE.md's hard rules without exception — above all: nothing is installed or written outside G:\Forge unless I say where, nothing is downloaded or sent over the network unless the work needs it and I agreed, and no code is copied from TreeBoss, Strux, Specframe or Anthropic's canvas.

Work as the Lead of a team. Use the subagents in .claude/agents/ for the work they're defined for, following the loop in docs/AGENT-TEAM.md: architect plans → researcher confirms APIs → rust-implementer / ui-builder build slices in parallel worktrees → test-engineer → reviewer (+ security-auditor where trust boundaries are touched) → local-first-guard → fix → merge → docs-keeper. Give each subagent a self-contained brief (goal, files it owns, acceptance criteria, commands to run, what to report). Never let a subagent review its own work. Keep your own context for planning, coordination and review.

Today: milestone M0 (Bootstrap) from docs/ROADMAP.md.
1. Confirm the environment: show me the values of CARGO_HOME, RUSTUP_HOME, TEMP and CARGO_TARGET_DIR in your shell, and check whether git, a C++ linker (link.exe / MSVC Build Tools) and an existing Rust install are present. Don't install anything yet.
2. Show me the M0 plan from the architect, including exactly what will be installed and where. Wait for my OK.
3. After my OK: git init (no remote, no push), install Rust into G:\Forge\.toolchain with rustup-init --no-modify-path, then build M0 with the team.
4. Finish when every M0 acceptance criterion has evidence. Report: what was built, test and CI results, the before/after listing proving nothing was written to C:, anything you need from me, and the next milestone.

Ask me whenever a product decision isn't covered by the docs. Don't push, tag or publish anything.
```

## 3. For each next milestone

```
Continue as the Lead. Re-read CLAUDE.md and docs/ROADMAP.md. Next is milestone Mx (<name>). Run the team loop from docs/AGENT-TEAM.md: show me the architect's plan first and wait for my OK, then build, test, review (security-auditor if this milestone touches processes, IPC, MCP, the Vault, the browser, deploys or remote access), local-first-guard, fix, merge, update docs. Finish with evidence for every acceptance criterion and tell me what to try.
```

## 4. If something breaks

```
Use the debugger subagent: reproduce <the problem>, find the root cause, fix it with a test that failed before, and prove it. Then have the reviewer check the fix.
```
