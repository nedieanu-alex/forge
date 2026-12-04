# Forge — product spec

Forge runs a team of AI coding agents on the user's own PC, using the CLIs they already pay for, and gives them an IDE, a real browser, a live design canvas, an SEO workspace and automations. Everything is local. Windows and macOS.

The approved designs are in `design/canvases/` (source) and on the live canvas: https://claude.ai/artifact/DfEBHYh7qq8A6qHYGe45Lw (owner-only; the files in `design/canvases/` are the same screens). When this spec and a canvas disagree, ask the user.

## 0. Agents first (D155)

Forge is built for AI agents to use as fully as people do, and with fewer tokens. Every feature has an **agent surface** as complete as its screen:
- **Readable state:** what the screen shows is available to agents as compact text with stable IDs, never only as pixels.
- **Typed actions:** every user action is also a named tool with typed inputs and clear errors.
- **Small changes:** agents patch what changed instead of re-sending whole files, pages or scenes.
- **Cheap checking:** undo or checkpoints, and a fast way to confirm the result.
- **Discoverable:** an agent can list what exists and what it can do in one call.

A feature is done only when an agent can drive it through tools alone (with a test), as well as when the owner has used it. Forge's own window is part of this: its controls are exposed to agents the same way the browser's are. The detailed plan comes from `docs/plans/agent-native-brief.md`.

## 1. App shell

**Title bar (left → right):** Forge logo · app switch **Code | SEO | Automations** · project switcher (Strux-style menu: recent projects, No project, Open folder…, Clone repository…, New project… (website/app/game), Link an SEO site…) · branch chip · **Agentic | IDE** switch (Code app only) · command search (Ctrl/Cmd+K) · **Agent browser** button · layout toggles (left sidebar, bottom panel, right panel) · Settings.

**Activity bar (Code app, IDE layout):** Sessions, Explorer, Search, Source control, Specs, Planner, Artifacts, Tests, Docs, Evidence, Automations (filtered to this project), SEO (this project's linked site). Bottom: plan-usage rings per engine, Settings.

**Status bar:** branch, code-index state ("synced · auto"), agents running, remote devices, version.

Canvases: `Main`, `IDE`, `ProjectMenu`.

## 2. Code app — Agentic mode (`Main`)
- **Left:** sessions of the *current project only* (Active / Earlier), filter, New session.
- **Center:** the lead's chat. Tool calls grouped into one line ("Explored the code · 1 index query, 0 file reads"). Plan cards. Checkpoint number with **Rewind**.
- **Composer (TreeBoss-style):**
  - Status slot above the box: one item by urgency — a plan question the agent is blocked on → a plan waiting for approval → a running goal → the lead and its heads.
  - Box with attachment chips (specs, plans, docs, files).
  - Footer: `+` (attach, goal, mention) · engine/model chip, or the Hydra pair "Opus → Codex ×2" · effort · agent (role) · **Build | Plan | Ask** · context ring · session settings · Send/Stop.
  - Ask mode: read-only, cheap model by default, shows cost under the answer.
- **Right — Heads:** one live window per head (subagent): status dot, name, role, engine·model·effort, +/− lines, "Now: …", a scrolling stream of its thinking and tool calls, and buttons **Interrupt**, **Message**, **Diff**, **Open ↗**. Heads are spawned **by the lead** when a Hydra pair is on — the user never spawns them by hand. With no pair, the panel is empty. All heads report to the lead.

## 3. Code app — IDE mode (`IDE`)
Explorer with git badges · editor tabs (syntax highlighting, change gutter showing lines agents changed, breadcrumbs) · bottom panel: Terminal (real PTY), Problems, Tests, Output · right panel tabs **Agent | Heads** with the same composer. Run dev server button.

## 4. Engines and Hydra
- Detect installed CLIs like TreeBoss does: `claude`, `codex`, `cursor-agent`, `opencode`, `gemini`, … (`forge doctor` lists them). Never see or store their sign-ins.
- Optional API keys (Anthropic, OpenAI) and local models (Ollama, LM Studio) for cheap jobs (titles, commit messages, ask mode).
- **Hydra pairs:** a lead config plus heads (same config for all heads, or per-role). Recipes ship built in. A pair is binding: the lead can't change a head's model.
- The lead gets Forge's MCP tools: `subagent_create | wait | send | list | interrupt | close | merge`. Each head works in its own **git worktree**; changes reach the user's checkout only through merge.
- Sessions resume the engine's own conversation. Checkpoints after every turn (hidden git refs) with rewind and fork.

## 5. Project views
- **Planner** (`Planner`): board across the project — Queued, Running, Needs you, Review, Done — with Approve/Answer on cards; side panel with the agent tree, a timeline and a live log. Graph and Timeline views.
- **Specs, Docs, Tests**: spec files in the repo (requirements → design → tasks), docs pages, test runs.
- **Artifacts** (`Artifacts`) — see §7.
- **Evidence** (`Evidence`) — see §8.
- **Design** (project design system: colours, type, components that artifacts and agents build from) — suggested, confirm with the user before building.

## 6. Agent browser (`Browser`)
- The system web view (WebView2 on Windows) embedded in the panel, driven over CDP by our own thin client over `tokio-tungstenite` (D124, D153). Nothing to install; the user sees the real page and types into it directly, and **Take over** hands control to the user.
- One tab per agent, plus **My tabs** for the user. Address bar, **LIVE** badge, **Pause / Take over / Stop**.
- Device presets: desktop 1440, laptop 1280, tablet 820, phone 390 (width, height, DPR, touch), switchable instantly.
- Side panel: the agent's steps (navigate, click, assert, screenshot…) with times; "Steer the agent" box read before its next step; console, network and elements panels; recording.
- Sign-ins come from the Vault and are never shown to the model.

## 7. Artifacts (`Artifacts`) — live canvas
Works like the canvas the user approved these designs on, and like Specframe:
- A canvas is a folder of small HTML artboard files plus a JSON index (positions, pages, notes). Rendered in the system web view (`wry`) with pan/zoom, artboards, layers, comments, Play (prototype links) and export (HTML, PNG, PDF, hand-off to IDE).
- **Token-light by design:** the agent edits through Forge's MCP tools — compact tree summaries, targeted patches (`set_text`, `update_styles`, `move_nodes`, `str_replace` on a file), app-generated skeleton blocks, format guide served once on demand. Never rewrite whole files; no screenshots unless asked. Each edit shows its token cost.
- **Live:** the user watches edits land; hand edits save to the same files.
- Types: Design, Doc, Slides, Dashboard, Whiteboard, Sheet (start with Design; others later).

## 8. Evidence + REA (`Evidence`)
- Investigations on a target (URL, Electron app, .exe, APK, folder); kind detected automatically. Runs are agent sessions.
- Web targets captured with the agent browser (HTML, accessibility tree, computed styles, assets, screenshot). Other targets go through **REA** (`rea-agents`, MIT, pinned version) as an MCP server; results saved with their evidence and limits.
- Findings (feature/UI) cite their evidence; status new → planned → built / dismissed. **Build selected** opens a brief that maps measured values to the project's own design tokens.
- REA readiness panel (Node, Ghidra + JDK, apktool, jadx, adb) with install help — installed only where the user chooses.
- Stored in the Forge data folder, not the repo; export a finding to docs to keep it in git.

## 9. SEO app (`SEO`)
Its own app (title-bar switch), with its own sites list; a site can be linked to a code project.
- Activity: Overview, Keywords, Pages, Audit, Automations (for this site), Reports.
- Works without Google: crawler/audit (titles, meta, headings, structured data, links, sitemap/robots), PageSpeed/Core Web Vitals, rank tracking for chosen keywords.
- Optional connections the user sets up: Search Console, GA4, Business Profile, Bing Webmaster.
- Metrics show "—" until connected. No invented numbers.
- Fixes land as branches in the linked repo for approval — never pushed to the live site.

## 10. Automations app (`Automations`)
One engine, reachable from its own app and filtered inside a project or an SEO site.
- Workflows are YAML files (readable, versioned). The user describes one in plain words and an agent drafts it.
- Triggers: manual (desktop or phone), schedule, git events (push, tag, merge), SEO events (rank drop, audit finding), webhook (local).
- Step types: **script** (no tokens), **agent** (only where judgment is needed), **gate** (user approval, incl. phone), **git**, **deploy**, **browser** (smoke test), **SEO** (index ping, audit).
- Each workflow declares what it can touch (repos, servers with keys from the Vault, sites). Production steps need a gate or a rollback rule.
- Example: Release to production — checks → AI review → approve → merge & tag → build → deploy → smoke test → re-index; rollback on failure.

## 11. Settings
General · **Appearance** (`SettingsAppearance`: installed themes list with colour strip + live preview, Zed store search, file-icon sets, density, UI font, editor font, follow-system dark/light pair) · Engines · Hydra pairs · Agents (roles) · Skills · **MCP servers** (one-click install from a list, or add manually by command/JSON; Test button) · Code index · Agent tools · **Remote access** (`SettingsRemote`) · Vault · Plan usage · Tools & Install map · Updates ("Check for updates" off by default).

## 12. Remote access (`SettingsRemote`, `Phone`)
Off by default. Modes: Off, Same Wi-Fi, Tailscale. Pairing by one-time QR code (short-lived), per-device tokens (revocable, expiring). Phone can: watch sessions/heads/agent browser, send follow-ups and start tasks, approve plans and merges, interrupt/stop, run/pause SEO automations. Terminal and file access are separate switches, off by default. Settings, MCP, Vault and shutdown are never reachable remotely. The phone UI is a web page served by Forge (`Phone`).

## 13. Code index
- **CodeGraph** first (MIT), installed on demand, auto-indexes every repo in the workspace and keeps itself in sync (Forge's file watcher triggers incremental syncs). Agents get `codegraph_explore`.
- An `Index` trait so the **3D LOD index** (`docs/INDEX-3D.md`) can replace it after it wins the benchmark (`docs/BENCHMARK.md`).

## 14. Emulators (later milestone)
- Android: Google's emulator controlled over gRPC, shown inside a Forge panel; scrcpy for USB devices. SDK and AVD images installed where the user chooses.
- iOS: only on macOS — Simulator via `simctl` + idb, shown in a panel. On Windows: Expo Go on a real device.

## 15. Brand
Name **Forge**. Logo: molten anvil with three sparks (`design/logo/`). Palette and type in `docs/DESIGN.md`.
