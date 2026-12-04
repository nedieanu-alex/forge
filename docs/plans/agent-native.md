# Agent-native Forge

Status: **accepted 2026-12-04.** The owner accepted all eight defaults in section 10; rows D156–D161 are in `docs/DECISIONS.md`. Nothing here is built. Source: `docs/plans/agent-native-brief.md` and D155.

## The goal in one paragraph

An agent working in Forge can use **every** feature of the app, built or not yet imagined (sessions, hand-off, compaction, settings per project, source control, terminal, browser, Planner, Artifacts, Evidence, SEO for one project, SEO across all client sites, Automations, plugins), as easily as it reads a file. It does this with few tokens, without scripts, and without setup. The owner's words: "like it's a part of you".

The answer is not a list of tools per feature. A list is always behind the app. The answer is **one door**: a single catalogue that every feature registers in, and that the window, agents, automations, the phone and plugins all go through. A feature that isn't in the catalogue can't be reached by the window either, so it can't exist without its agent side.

## What exists today (checked in the code, 2026-12-04)

| Area | Built? | The window reaches it through | An agent reaches it through | Gap |
|---|---|---|---|---|
| Projects | yes | `OpenProject`, `ListProjects` | nothing | all |
| Sessions and turns | yes | `ListSessions`, `CreateSession`, `UpdateSession`, `DeleteSession`, `StartTurn`, `InterruptTurn`, `Rewind` | nothing | all |
| Engines and agents | yes | `Engines`, `ReadAgentOptions`, `AddAgent`, `RemoveAgent`, `SetModelUpdates` | nothing | all |
| Hydra heads | yes | `Heads{…}` | `subagent_create, wait, send, list, interrupt, close, merge` (lead only) | reading a head's stream and diff |
| Source control | partly (R9) | `Repo`: blob, status, diff, stage ×6, commit, branches, create, switch | nothing (agents use `git` in a shell) | hunks, checkpoints, the user's view |
| Terminal | yes | `Term`: open, close, list, input, resize, subscribe, snapshot, state | nothing | all |
| Code index | yes | `Index{…}` | `codegraph_explore`; `forge index …` CLI | status, sync |
| Agent browser | yes | `Browser{…}` | 13 `browser_*` tools | tabs, device and history admin |
| Editor, Problems, Tests panels | yes | window-only state | nothing | "open this file for the user", problems list |
| The window itself | yes | — | `forge --screenshot` only | all |
| Hand-off, compaction, session ledger | **no** | — | — | new behaviour |
| Settings (app and per project) | **no** (M8; only `kv_get`/`kv_set` keys exist) | — | — | new behaviour |
| Planner, Specs, Docs, Artifacts, Evidence, SEO, Automations, Remote, Vault, Plugins | **no** (those crates are empty) | — | — | can be built agent-first from line one |

Summary: agents have 21 tools covering 3 of about 10 built areas. The second door (`ToolBackend` in `crates/forge-mcp/src/tools.rs`) is written by hand, one method per feature, which is why it fell behind. The good news: the daemon already owns all state and the window is only a client, and every unbuilt feature can start on the new model with nothing to retrofit.

## 1. Principles

Each one is written so a reviewer can check it.

**P1 — One door.** Every feature registers its **resources** (state to read) and **actions** (things to do) in the catalogue (`forge-core::surface`). The window calls actions by ID. So do agents, the command palette, automations, the phone and plugins.
*Check:* the `Request` enum is matched without a wildcard in one function that maps each variant to a catalogue ID or to a named entry in `NOT_FOR_AGENTS` with a reason. Adding a variant without deciding is a compile error.

**P2 — What the screen shows, an agent can read as text.** Every screen's data is a resource: compact lines, stable IDs, a revision number, paging. Never only pixels.
*Check:* for each screen, a test reads the resource and asserts the same rows the headless UI test sees.

**P3 — Every control names its action.** A button, switch or menu item is built with an agent ID and the catalogue action it runs, or is marked view-only (collapse, scroll, tab focus).
*Check:* a headless test walks each screen's accessibility tree; the count of interactive nodes without an agent ID is a ratchet that can only go down (same idea as the comment ratchet, D144).

**P4 — Writes are small, checked and undoable.** A write is a patch against a revision. A stale revision fails with `Stale` and the new revision (as `RepoError::Stale` does today). Every write answers with what changed and, where possible, an undo token.
*Check:* each write action has a test for stale input and for undo.

**P5 — Errors teach.** An error has a code, one line of plain text, the valid values when the input was wrong, and the next step when there is one ("Open Forge to use the browser"). Nothing fails silently and nothing returns success without doing the work.
*Check:* snapshot tests of every error an action can return.

**P6 — Flat token cost.** Adding features must not make every turn more expensive. The tools an agent sees per turn stay under a fixed token budget, and the rest is found on demand (§2, Discovery).
*Check:* a test measures the size of `tools/list` for each turn kind and fails over the budget.

**P7 — Able is not the same as allowed.** Every action has a permission class. Agents never approve their own requests, never change their own permissions, and never touch the Vault, remote access or shutdown.
*Check:* tests for every refusal; protected controls can't be clicked through `forge_ui_*`.

**P8 — Don't wrap what agents already do well.** Agents have file reads, edits and a shell. Forge adds tools for what **Forge owns**: its state, its screens, its services. `repo.commit` exists because the window and automations need it; an agent may still just run `git commit`.
*Check:* review. A proposed action that only repeats a shell command needs a second caller (window, automation or phone) to justify it.

**What "done" means for an agent surface** (added to rule 7 for every feature):
1. its resources and actions are in the catalogue, with the compile check and the control ratchet passing;
2. a test drives the feature's main job end to end through tools alone, with a scripted model (no tokens);
3. its tasks are in the ergonomics benchmark (§4), and the numbers are inside the targets;
4. the owner has used the screen in the real exe (the M7.5 rule, unchanged).

## 2. The agent surface spec

### The template each feature fills in

| Part | What the feature declares | Rules |
|---|---|---|
| **Resources** | paths such as `sessions`, `session/42/ledger`, `seo/sites`, `seo/site/7/audit/latest`, `planner/cards` | compact text by default, JSON on request; `rev`; `limit` and `after`; `fields` to trim; `since=<rev>` returns only what changed; default answer ≤ about 800 tokens with a `more` cursor |
| **Actions** | IDs such as `session.handoff`, `seo.audit.run`, `planner.card.move`, `settings.set` | typed input (the JSON-Schema subset already fixed in D152), typed output, one line of help, an example |
| **Scope** | `app`, `project`, `site` or `session` | a turn starts with its own project and its linked site; anything wider needs a grant (below) |
| **Class** | `read`, `write`, `external` (network, push, deploy, send), `destructive`, `admin` | decides who may call it and when a person must approve |
| **Events** | topics such as `session.turn.ended`, `seo.audit.finished`, `planner.card.changed` | reached with `forge_wait`; payloads carry IDs and counts, never file or prompt text |
| **Errors** | the codes it can return | P5 |
| **Undo** | none, an undo token, or a checkpoint | P4 |
| **Long work** | actions that take more than a few seconds return a run ID at once | progress is a resource; completion is an event; never a tool call that hangs (D137's 55 s ceiling stays) |

IDs are already short (`SessionId`, `ProjectId`, `HeadId`, `TurnId` are integers). New features keep that: integers or short slugs, never UUIDs.

### Discovery: how an agent finds things cheaply

The cost problem is real: about 15 features with 10 actions each would be 150 tool definitions, paid for on every turn. Three layers keep it flat:

1. **A primer of about 150 tokens at the start of each turn**, written by Forge: which project, session and mode, the context used, and the five entry tools below.
2. **Five entry tools, always present:**
   - `forge_find(query?, feature?)`: one line per match, e.g. `seo.audit.run(site, scope?: all|changed) → run   [external]`. This line is enough to call the action.
   - `forge_read(resource, …)`: read state.
   - `forge_do(action, input)`: run an action. A wrong input returns the schema and a corrected example, so the second try works.
   - `forge_wait(topics, budget_s)`: sleep until something changes, without polling.
   - `forge_batch(steps[])`: several reads and actions in one round trip, stopping at the first error.
3. **A kit of native tools chosen for the turn**, for the things done constantly: the session's own controls, plus the current app's top actions (Code: session, repo, terminal; SEO: site, audit, keywords). Existing names stay (`subagent_*`, `browser_*`, `codegraph_explore`). A catalogue ID maps to a tool name by replacing dots with underscores.

Clients that load tool definitions on demand (Claude Code does) can be given the full list; the kit is for those that can't. Which mix is cheapest is not known yet; §4 measures all-native against entry-tools-only against the kit.

### Scope and permission

| Class | Ask / Plan turn | Build turn | Notes |
|---|---|---|---|
| `read` in own project and site | yes | yes | |
| `read` across projects and sites | with the **workspace: read** grant | same | needed for "all my client sites" |
| `write` in own project and site | no | yes | |
| `write` elsewhere | no | with **workspace: write** | |
| `external`, `destructive` | no | a person approves each one, unless a standing rule the owner wrote allows it | approval shows in the composer's status slot, the Planner's "Needs you" column, and on the phone |
| `admin` (permissions, grants, Vault, remote access, shutdown, network switches) | never | never | people only |

Why grants and not "the agent can do everything": the agent browser reads web pages, and a hostile page can try to steer the agent. Without grants, a page read in client A's project could trigger a deploy for client B.

Grants are set per project and per agent role, in Settings (M8). The grant screens are new UI, so they get a canvas first.

### How it plugs in

- `forge-core::surface`: the `ActionSpec` and `ResourceSpec` tables, one per feature module, collected by one `catalogue()` function.
- Daemon: `Request::Act` and `Request::Read` dispatch to the **same handler functions** the typed variants call. The typed variants stay (terminal keystrokes should not go through JSON). Protocol goes to 15.
- `forge-mcp`: the hand-written `ToolBackend` methods are replaced, one feature at a time, by a generic path over the catalogue. `McpScope` gains the grants.
- **Command palette (S5):** Ctrl+K lists catalogue actions. People and agents see the same commands, and plugin commands (M8.5) land there too.
- **Plugins (M8.5):** a plugin's tools, commands and panels register in the same catalogue. Plugin panels are declarative (`PanelView`), so they are readable as text with no extra work.
- **Automations (M12):** a workflow step can call any catalogue action. Script steps doing so cost no tokens.
- **Phone (M13):** the route policy is the class table above, default deny.

## 3. Sessions that manage themselves

These are new behaviours, not just new tools. They are what "hand off and compact by yourself" needs.

| Action | What it does |
|---|---|
| `session.context` (resource) | tokens used and limit, per turn breakdown; also in the primer once past a threshold |
| `session.ledger` (resource, patchable) | goal, phase, next step, decisions made, open questions, files in play. Kept by Forge, updated by the agent in a few tokens at natural points |
| `session.handoff(to: new or id, brief?, engine?, model?)` | starts or messages another session with the ledger, the brief and the attachments; returns its ID; the old session is marked handed off |
| `session.compact()` | keeps the Forge session (same row, transcript, checkpoints) and replaces the engine's conversation with a fresh one seeded from the ledger and the last turns. Takes effect at the next turn boundary |
| `session.fork`, `session.rewind`, `session.send`, `session.read` | fork with merge-back, rewind to a checkpoint (exists as `Rewind`), message another session, read a transcript in compact form |

Honest limits:
- An agent cannot shrink its own context in the middle of a turn. `session.compact` is a request that Forge carries out between turns.
- Whether an engine's own compaction can be triggered from outside (Claude Code, Codex, ACP agents) is **not verified**. A `researcher` pass settles it before the slice starts. The ledger path above works for every engine either way.
- A ledger is only as good as what the agent writes in it. The acceptance test is a hand-off after which the new session finishes the task without re-reading the old transcript.

**Settings per project.** `settings` resource and `settings.set`, in layers (app default, then project). Classes: ordinary settings (dev command, verify commands, index on or off, default pair, browser tools) are `write`; security settings are `admin`. This pulls the settings **store** forward from M8; the Settings pages still arrive in M8.

## 4. Forge controls itself (`forge_ui_*`)

**Purpose.** This is the checking layer, and the fallback for anything not in the catalogue yet. It is not the main way to use the app: a click path costs more tokens than one action. Its first job is to let agents test every screen without screenshots.

**Where the tree comes from.** `eframe` is already built with the `accesskit` feature. The tree lives in the window process, so the path is: MCP server → daemon → a push to the window → reply. That is the pattern the browser already uses (`OpenView`), with the same `NoWindow` answer when no window is open. How egui 0.38 exposes the tree without a screen reader attached needs a short `researcher` check.

**Snapshot.** An indented outline: role, label, value, state (disabled, checked, selected, focused), ref.

```
window "Forge — G:\Forge"
  title_bar
    switch "Code | SEO | Automations" = Code            [title.app]
    button "Agent browser"                              [title.browser]
    search "Search (Ctrl+K)" disabled: "arrives in S5"  [title.search]
  sessions (14 rows, showing 1–9)
    row "Fix terminal focus" selected                   [session.row:42]
  web view: browser tab 3 → use browser_snapshot
```

- Arguments: `root` (a ref or a named region), `depth`, `interactive_only`. Default answer ≤ about 1,500 tokens.
- Long lists are virtualised, so only visible rows are in the tree. The snapshot says "14 rows, showing 1–9"; the data itself comes from the resource (`forge_read("sessions")`).
- Native web views (browser tabs, later the artifacts canvas) are not in egui's tree. The snapshot names them and points to `browser_snapshot` or `canvas_tree`.

**Refs.** Named controls get a stable agent ID through one helper in `forge-ui` (`composer.send`, `session.row:42`), which also gives P3 its ratchet. Unnamed nodes get a short ref valid for that snapshot. An action on a ref whose node is gone or changed answers `StaleRef` and says to snapshot again.

**Actions.** `forge_ui_click`, `forge_ui_type`, `forge_ui_key`, `forge_ui_scroll`, `forge_ui_wait_for`, `forge_ui_assert`, and `forge_ui_screenshot(region)` as the last resort.
- Clicks are real pointer events at the control's centre, so they go through the same hit-testing as a person's click.
- Each action answers after the UI settles: what changed in the tree (capped), where focus is, any banner or toast, and **which catalogue action ran**.
- If the click landed on a different node than the one asked for, the answer says which. That is exactly the information missing for the open "My tabs ignores clicks" bug.

**Safety.**
- Local only: the same per-turn capability as the other tools, with a new scope `ui: none | read | drive`.
- `drive` is off by default and is a per-project switch ("Agents may operate the Forge window"). It is on for the Forge project itself.
- While an agent drives, the window shows a banner with **Take over** and **Stop**, like the browser's. This is new UI: canvas first.
- Protected regions (approval prompts, grants, Vault, remote access, security settings) appear in the snapshot as `protected` and refuse clicks. An agent can never approve its own request.

**Testing a fresh build.** An agent working on Forge inside Forge needs to drive the exe it just built, not the one it runs in. The same snapshot and action code runs against a headless egui context inside tests. Driving a second real exe without showing a window is **not solved** and gets a spike (§9, question 6).

## 5. Measurement: the ergonomics benchmark

A second suite in `crates/forge-bench`, next to the code-index one.

**Arms.**
- `scripts`: shell, file tools and `forge --screenshot`. What agents do today.
- `ui`: `forge_ui_*` only.
- `direct`: the catalogue.
- Inside `direct`, three discovery set-ups: all tools native, entry tools only, kit.

**Tasks.** About 12 to start, on what is built; each milestone adds its own. Each has a checker.

| Feature | Task |
|---|---|
| Sessions | create a session on a given engine and model, send a prompt, report the answer |
| Sessions | find the running sessions and interrupt one |
| Sessions | hand off a half-done task; the new session finishes it |
| Settings | set this project's dev command and read it back |
| Source control | stage two named hunks and commit them |
| Terminal | run a command in a Forge terminal, report the exit code and last error line |
| Browser | open a page, assert a text, report a failed network request |
| Window | list every disabled control on the IDE screen with its reason |
| Hydra | start two heads, wait, merge the one whose check passes |
| Later | run an audit on a site and list the five worst findings; the same across all sites; move a Planner card; change a headline on two artboards (M9 already has a < 2k token target) |

**Metrics per run.** Input and output tokens, tool calls, wall time, success, retries, **first-call success** (the first call to each action had valid input), **tool-caused failures** (timeouts, stale refs, unclear errors, wrong success), and the tool-list size per turn.

**Targets.** These are guesses until the baseline exists; they are fixed after the first run.

| Metric | Target |
|---|---|
| Tokens, `direct` vs `scripts`, median per task | at least 5× lower |
| Task success, `direct` | ≥ 95% over 3 runs |
| Tool-caused failures | < 1% of calls |
| First-call success | ≥ 95% |
| Tool-list size per turn | ≤ 3,000 tokens |
| Median resource read | ≤ 800 tokens |

This is what "100% accuracy" becomes: near-zero failures caused by the tool, and agent mistakes that are cheap to see and undo.

**Cost.** Plumbing tests use a scripted model and cost nothing. The benchmark uses real engines and the owner's plan usage, so it runs only when asked: once for the baseline, then once per milestone.

## 6. Roadmap changes

### New slices inside M7.5, before S5

| Slice | What | Accept |
|---|---|---|
| **AN0** | Land the uncommitted WebView2 browser work and the daily-use blockers | clean `main`; touched tests pass |
| **AN1** | Catalogue, `Act`/`Read`, the five entry tools, the primer, the compile check, the tool-list budget test | an agent lists the catalogue and calls one read and one action end to end (scripted model) |
| **AN2** | `forge_ui_snapshot` and actions, agent IDs on the title bar, sessions and composer, the control ratchet | an agent reports every disabled control on the Agentic screen; the "My tabs" bug is reproduced or explained through the tools |
| **AN3** | Existing features into the catalogue: projects, sessions, engines, heads, repo, terminal, index, browser admin, "open in editor" | each area's main job driven through tools alone (tests) |
| **AN4** | Session ledger, hand-off, compact, context; the project settings store | a hand-off test where the new session finishes without the old transcript; `settings.set` refuses a security key |
| **AN5** | Benchmark baseline on the starting tasks | report in `bench/reports/`; targets fixed |

AN2 turns S8 (the dead-control sweep) from a manual inventory into a generated one.

### What each milestone's acceptance gains

| Milestone | Added line |
|---|---|
| M7.5 S5 palette | the palette lists catalogue actions; a new action appears in it with no palette code |
| M7.5 S6 source control | every new repo operation is an action first, a button second |
| M8 | an agent sets a project setting, adds an MCP server and moves a Planner card through tools only; an `admin` setting is refused (test) |
| M8.5 | a plugin's tool, command and panel show in `forge_find` and are readable and callable with no plugin-specific code in `forge-mcp` |
| M9 | canvas tools are catalogue entries; the existing < 2k token target stays |
| M10 | an agent opens an investigation, captures a target and files a finding with its evidence through tools only |
| M11 | an agent audits the fixture site, lists findings **across all sites**, and opens a fix branch; reading another site without the workspace grant is refused (test) |
| M12 | a workflow's script step calls a catalogue action with no tokens; an `external` action in a workflow needs its gate |
| M13 | every phone route maps to a catalogue class; default deny (tests exist per denied route already) |
| M15 | `emulator_snapshot` and `emulator_tap` follow the browser tools' shape |

**Can wait:** M13, M15 and M16 keep their place. The 3D engine starts after M9 (§7).

**Honest cost:** AN1 to AN5 delay S5, S6 and the Hydra items. I think that is right, because every later slice is built and checked faster with them, but it does mean the palette and source control arrive later than the current M7.5 order says.

## 7. The 3D engine

A separate project, connected to Forge as a plugin. First version only:

| It does | It deliberately doesn't |
|---|---|
| A scene as data: a tree of nodes with stable IDs, changed by patches | freehand sculpting, texture painting |
| Shapes from parameters and rules: primitives, booleans, extrude, lathe, arrays, signed-distance shapes, node graphs | character rigging and animation (later) |
| Spatial questions answered in numbers: bounds, distance, overlap, "is it on the floor", "does the camera see it" | a human editing UI beyond a viewport |
| Constraints the agent can rely on: place on, align to, keep a gap of, face towards | simulation (cloth, fluids) |
| A render after each change, from several fixed views, small images, plus a text description of what changed | replacing Blender for artists |
| Import and export glTF (and USD later) so work moves to and from Blender | |

**Architecture sketch.** A Rust service owning the scene (a document with revisions and undo, the same patch model as the artifacts canvas), a geometry kernel for the parametric shapes, a renderer on wgpu, and a surface that registers in Forge's catalogue through M8.5. Building on Bevy and wgpu rather than from scratch is the brief's proposal and I agree in principle, but I have **not verified** how well Bevy fits a patch-driven document with headless rendering. That is the first spike.

**Agent tools.** `scene.tree`, `scene.patch`, `scene.query` (the spatial questions), `scene.constrain`, `scene.render(views)`, `scene.undo`, `asset.import`, `asset.export`. All follow §2.

**Main risks.**
- The geometry kernel is the hard part. Robust booleans alone are a long-standing problem; we should use an existing MIT or Apache crate and accept its limits.
- Agents judge looks poorly from numbers alone. Renders are still needed, so image tokens don't go to zero. The win is fewer of them.
- Scope creep towards "all of Blender". The "doesn't" column is the defence.

**When.** After M8.5 (it connects as a plugin) and M9 (the patch model is proven on the canvas). A two-week design spike can start earlier without touching Forge.

## 8. Multi-agent creation

Built on Hydra, with the catalogue as the shared ground.

- **Shared state.** Every resource has a revision. Two agents never overwrite each other silently: the second write gets `Stale` and re-reads.
- **Claims.** `claim(resource, ttl)` is an advisory lease anyone can read ("card 12 claimed by head ui-builder for 10 min"). It expires by itself, so a dead head never blocks work.
- **Granularity.** Code is isolated by worktree (built). The canvas is patched per artboard and node. A 3D scene is claimed per subtree. SEO fixes are a branch per site.
- **Hand-offs.** The ledger plus `session.handoff`; between tools, an exported asset (glTF into the project) and an event.
- **Review.** A head's "done" is a claim until the lead's check against the item's acceptance passes (D147g). The check uses the same tools: read the resource, run `forge_ui_assert`, compare a render.
- **Waiting.** `forge_wait` on events, so idle agents cost nothing.
- **Across tools.** The 3D engine is one more surface in the same catalogue, so a lead can direct a web head, a 3D head and an SEO head with one vocabulary.

Not solved: merging two agents' edits to the same node or subtree. The plan is to prevent it with claims, not to merge.

## 9. Where the brief's conclusions change

1. **`forge_ui_*` as the first step:** it is the right first step for testing, not the main road for using the app. Direct actions are (§2), and the two are built together (AN1, AN2).
2. **"No feature ships without its agent surface":** right, but a review rule drifts. P1 and P3 make it structural: a compile error and a ratchet.
3. **Missing from the brief:** the token cost of the tool list itself (P6), permissions (P7), work across projects and sites, and automations reusing the same actions without tokens.
4. **The accessibility tree** doesn't cover native web views, and virtualised lists expose only visible rows. Both are handled in §4.

## 10. Decisions for the owner

| # | Question | Recommended |
|---|---|---|
| 1 | Do AN0 to AN5 go before S5 and S6, delaying the palette and source control? | Yes |
| 2 | May an agent read other projects and all SEO sites by default, or only with a grant? | Only with a grant, set per project and role. One switch to give it to your own lead sessions |
| 3 | Which actions always need your approval? | `external` and `destructive` (push, deploy, delete, send, anything on the network that changes something), unless a rule you wrote allows it |
| 4 | May an agent hand off or compact its own session without asking? | Yes: nothing is lost (the transcript and checkpoints stay), and it shows as a line in the chat |
| 5 | May agents operate the Forge window in ordinary projects? | Off by default, on for the Forge project; a banner with Take over and Stop while it happens |
| 6 | Driving a freshly built exe for tests: is a hidden second window acceptable on your PC, or headless only? | Headless only until a spike shows a hidden window is truly invisible (no taskbar entry, no focus change) |
| 7 | Spend plan usage on the benchmark baseline (about 12 tasks × 3 runs × 3 arms)? | Yes, once, on a cheap model where the arm allows it |
| 8 | Where does the 3D engine live, and when does its design spike start? | Its own folder on G: that you choose; spike after M8.5 |

## DECISIONS rows (accepted, copied to `docs/DECISIONS.md`)

- **D156 — One door.** Every feature registers resources and actions in `forge-core::surface`; the window, MCP, palette, automations, phone and plugins use it; compile check over `Request`; control ratchet.
- **D157 — Discovery.** A turn primer, five entry tools, a per-turn kit under a token budget; the mix is fixed by the benchmark.
- **D158 — Classes and grants.** `read | write | external | destructive | admin`; workspace grants; agents never approve or change permissions.
- **D159 — Self-managing sessions.** Ledger, hand-off, compact at turn boundaries, context as a resource.
- **D160 — `forge_ui_*`.** Snapshot from the accessibility tree, agent IDs, pointer-event actions with confirmation, protected regions, `drive` off by default.
- **D161 — Ergonomics benchmark.** Arms, metrics and targets of §5; runs on request.
