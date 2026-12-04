# Brief: plan Forge as an agent-native toolset

You are helping plan the next stage of **Forge**. Your job is a written plan, not code. If you are running in `G:\Forge`, read the files named below before planning. If you can't read files, work from this brief and say which parts you couldn't check.

## The owner's goal, in their words (2026-12-04)

> "Create Forge to be the 'ultimate' tool for creating websites/apps/games, SEO and automation of agents, using AI. The part with using AI is the most important part. I want you, and any other agent, to use this tool comfortably 100% of the time with 100% accuracy, meaning you being able to access any part of the app and feature natively without complicated scripts and annoying setup. This will make it so that you will use less tokens and work faster because it's made by you for you (agents)."

> "I want to create this tool and another one, a 3D rendering engine to replace Blender or any other engines where AI can connect to it, but can't use it well, meaning you can't use 100% of your skills, and you are limited in many ways and use a lot more tokens for workarounds."

> "The goal is to have these tools, and maybe more in the future, to be able to create amazing things together with multiple agents. Built in Rust for speed, efficiency."

## What Forge is today

- A local-first desktop app in Rust (UI: egui/eframe) for Windows and macOS. It runs the coding-agent CLIs already installed and signed in on the PC (Claude Code, Codex, Devin and other Agent Client Protocol agents) as a team. A "lead" session spawns "heads" (sub-agents in their own git worktrees, the feature called Hydra) and merges their work.
- Built so far (milestones M0–M7, now stabilising in M7.5): a background service with a database, agentic chat, Hydra, an IDE (editor, terminal, basic git), a code index, and an agent browser.
  - The browser is a WebView2 tab inside the Forge window. Agents drive it through MCP tools (`browser_navigate`, `browser_snapshot` returning element refs, `browser_click` by ref, and others).
  - Forge also runs its own MCP server (`forge mcp-serve`) that gives agents Forge tools.
- Planned: settings and MCP manager (M8), plugins with declarative UI that run out of process (M8.5), a live artifacts canvas with patch tools (M9), evidence (M10), an SEO app (M11), automations (M12), remote/phone access (M13), packaging (M14), emulators (M15), a 3D code-index view (M16).
- Files to read: `CLAUDE.md` (hard rules), `docs/PRODUCT.md` (§0 states the agents-first rule), `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/plans/M7.5-stabilize.md` (current order), `docs/plans/M8.5-plugins.md`, `docs/research/kirocrew.md` (an Apache-2.0 reference project; behaviour can be studied, code is not copied), `docs/DECISIONS.md` (D-numbers; D155 records this goal).

## Hard rules the plan must respect

- Local-first. No Forge accounts, servers or telemetry. Network only for what the user turned on. Nothing downloaded by default.
- Nothing installed or written outside the working folder (`G:\Forge` while building). If something must live elsewhere, ask the owner where.
- Full Rust. The only non-Rust runtimes allowed are the system web view (wry) and, if needed, Chrome for Testing. No Electron or Node in the app.
- Write our own code. Never copy from TreeBoss, Strux, Specframe or Anthropic's artifact canvas. MIT/Apache crates and tools are fine, with their notices kept.
- New UI gets an editable design canvas with two proposals before any code. The owner approves designs.
- A feature is done only when it's proven: tests pass, and the owner has used it in the real exe.

## What the lead (Claude Opus) already concluded, to challenge or build on

1. **What makes a tool comfortable for agents is its interface, not mainly its speed:**
   - state that can be read as compact text, not pixels;
   - every action as a named, typed tool with clear errors;
   - small patches instead of re-sending whole files or scenes;
   - stable IDs;
   - cheap checking (undo, checkpoints, a fast "did it work?").

   Rust keeps this fast; the interface saves the tokens.
2. **"100% accuracy" should become a measurable target:** near-zero failures caused by the tool, and mistakes caught cheaply. Measure it with a benchmark: tokens, tool calls and success rate per task, done through Forge versus through scripts and screenshots. Forge already has a benchmark harness (`docs/BENCHMARK.md`).
3. **Proposed rule: no feature ships without its agent surface** (tools, readable state, and a test that an agent can drive it).
4. **First concrete step: Forge controls itself.** egui can expose its widgets as an accessibility tree (AccessKit). With that, Forge would offer `forge_ui_snapshot` and `forge_ui_click(ref)`, like the browser tools, so agents can use and test every screen without screenshots. In the session that produced this brief, checking the app by screenshots cost many tokens and left one bug unexplained.
5. **3D engine:** replacing all of Blender isn't realistic. Beating it *for agents* is:
   - the scene as data, with stable IDs, changed by patches;
   - shapes built from rules and parameters (procedural, signed-distance and node-based), not freehand sculpting;
   - spatial answers in numbers (bounds, distances, overlaps, "on the floor", "visible to the camera");
   - a render after every change, from several views;
   - constraints the agent can rely on ("place on", "align to", "keep a gap of").

   Build on Bevy (MIT/Apache) and wgpu rather than from scratch. Keep glTF/USD compatibility with Blender. Connect to Forge through the M8.5 plugins. Build it as its own project, inside Forge, after Forge's core is usable.

## What I want from you

A plan document (if you can write files: `docs/plans/agent-native.md`) with:

1. **Principles:** the agent-first rules for every Forge feature, written so they can be checked in review. Include what "done" means for an agent surface.
2. **The agent surface spec:** a template for how any feature exposes itself to agents (tools, state, events, errors, IDs, patches, permissions), and how agents discover what exists cheaply.
3. **Forge controls itself:** the design of `forge_ui_*` (what the snapshot contains, how refs stay stable, how actions are confirmed, how it stays safe and local), and how it plugs into the existing MCP server.
4. **Measurement:** the agent-ergonomics benchmark (tasks, baselines, metrics, targets) that turns "comfortable and accurate" into numbers.
5. **Roadmap changes:** where this work goes in the existing milestones. What moves earlier, what each milestone's acceptance gains (e.g. "an agent can do X through tools only"), and what can wait.
6. **The 3D engine:** scope for a first version (what it does and deliberately doesn't do), architecture sketch, the agent tool set, the main risks, and when to start relative to Forge.
7. **Multi-agent creation:** how several agents work together across Forge and the 3D engine (shared state, locking, hand-offs, review), building on Hydra.
8. **Risks and open questions** for the owner. Keep it to the decisions only the owner can make, each with a recommended answer.

Be concrete and honest: say what is hard, what you're unsure of, and where this brief's conclusions are wrong.
