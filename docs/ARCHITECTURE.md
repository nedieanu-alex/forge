# Forge — architecture

## Processes

```
forge-app (egui window) ──IPC──▶ forged (daemon, tokio)
                                   ├─ spawns engines: claude -p … / codex exec … / <agent> acp (inside the ProcessFence)
                                   │     └─ MCP stdio ─▶ forge mcp-serve ──IPC──▶ forged   (forge_find/read/do/wait/batch, forge_ui_*, subagent_*, artifacts_*, evidence_*, browser_*)
                                   ├─ WebView2 child views of the Forge window (CDP on loopback) — agent browser (D133, D153)
                                   ├─ wry web view host — artifacts canvas, previews
                                   ├─ CodeGraph / REA / other MCP servers (on demand)
                                   ├─ HTTP+WebSocket listener for the phone (off by default)
                                   └─ SQLite (forge.db in the data folder), files in project .forge/
```

- The **daemon** owns all state and long work; the UI is a client. Closing the window doesn't kill running agents; quitting from the tray does (after asking).
- **IPC:** local only — a named pipe on Windows, a Unix socket on macOS — with a token file in the data folder (`ipc/token`). Never a TCP port unless remote access is on.
- One binary `forge` with subcommands: `forge` (UI), `forge daemon`, `forge mcp-serve`, `forge doctor`, `forge run|send|ls|attach` (CLI client like `trb`).

## Crates (`crates/`)

| crate | owns |
|---|---|
| `forge-paths` | **Every path.** Data folder, project `.forge/`, `ProcessFence` (env redirection), `InstallMap`, C:/home watch. No other crate computes OS paths. |
| `forge-core` | Domain types (Project, Session, Turn, Head, Pair, Workflow…), IDs, events, errors. `surface/` is the agent catalogue (specs, schema, errors, primer, the exhaustive `exposure()` map; D164); `ui_drive` has the `forge_ui_*` wire types; `title` derives session titles from the first prompt. |
| `forge-store` | Storage behind a `Store` trait. v1: SQLite via `rusqlite` (bundled), WAL, migrations. Turso (Rust SQLite rewrite, same file format) can replace it later without a data migration. |
| `forge-daemon` | Tokio runtime, IPC server, event hub (pub/sub + persisted events table so late clients replay), schedulers. `surface_wire` runs `Act`/`Read`/`Wait` through the one `handle_request`; `ui_wire` routes `forge_ui_*` calls to the window that hosts the driver (dev builds only, D168). |
| `forge-engines` | Engine registry: detect CLIs, build argv/env per engine, stream parser (NDJSON → events: progress, tool calls, final answer, usage, session id), resume, interrupt, idle/ceiling timeouts. Only Claude Code and Codex are native rows. Every other agent runs through one generic Agent Client Protocol engine (`acp/`, D145): our own JSON-RPC client over the agent's stdio, one process per turn (`initialize`, `session/load` or `session/new` with the Forge MCP server in `mcpServers`, `session/set_config_option`, `session/prompt`), permission and `fs/*` requests answered by Forge inside the turn's root. The agent list is the ACP registry (pinned copy, or the kept copy in `<data>/acp/registry.json`) matched against PATH, plus agents the user adds by command; the daemon (`acp_agents.rs`) keeps each agent's models, efforts and modes in `<data>/acp/options/`. |
| `forge-hydra` | Pairs, roles, lead contract, subagent tools, worktree lifecycle (create, finalize, merge, cleanup), merge as uncommitted changes. |
| `forge-git` | git via `gix` where possible, `git` CLI (argv only, never a shell) for the rest; checkpoints in hidden refs. |
| `forge-mcp` | MCP server (`forge mcp-serve`, stdio) and MCP client registry for user servers; install-from-list and manual JSON. Tools: the five entry tools (`forge_find`, `forge_read`, `forge_do`, `forge_wait`, `forge_batch`; `entry_tools.rs`), `forge_ui_*` (`ui_tools.rs`), `browser_*`, `subagent_*`. |
| `forge-index` | `Index` trait; `codegraph` backend (external binary, on-demand install, auto-sync via `notify`); later `index3d`. Bench harness hook. |
| `forge-install` | Generic pinned-archive installer used by CodeGraph: streamed download with running SHA-256, size check, zip-slip-safe extract, atomic rename, `InstallMap` record. Only runs on request, into a user-chosen folder. |
| `forge-browser` | `BrowserService` (the daemon's only CDP client): attaches to the WebView2 views the Forge window hosts (D133, D153: `OpenView`/`CloseView` pushes, marker-URL handshake, one profile and CDP link per owner — the user's `.forge\browser\profile`, each agent session's `.forge\browser\agents\<session>`, removed when the session is deleted), our own thin CDP client over `tokio-tungstenite` behind a `CdpLink` trait (D124; `chromey` was not used), no browser launched or downloaded, `NoWindow` when the window is closed, history (back/forward/reload), screencast only for recordings, device presets, URL/download policy, steps, steer, a `SignIns` seam (Vault sign-ins are not built). |
| `forge-canvas` | Artifacts format (index JSON + HTML artboards), MCP tools for token-light edits, `wry` host, live reload, export. |
| `forge-evidence` | Investigations, captures, findings, REA MCP wiring, readiness checks. |
| `forge-seo` | Sites, crawler, audits, PageSpeed, rank tracking, optional Google connectors (OAuth by the user). |
| `forge-auto` | Workflow YAML schema, runner, triggers, step executors, gates, run history. |
| `forge-remote` | LAN/Tailscale listener, pairing, device tokens, default-deny policy, phone web UI assets. |
| `forge-vault` | Encrypted secrets (AES-256-GCM, key in the data folder, associated data per scope). |
| `forge-ui` | egui app: shell, title bar, activity bar, panels, composer, heads windows, editor (tree-sitter highlighting), terminal (`portable-pty` + a VT parser), themes (Zed theme JSON import), icon themes. `drive/` reads the egui accessibility tree (snapshot, refs, agent IDs, driver, headless window) for `forge_ui_*`. |
| `forge-app` | The binary, wiring, single-instance, tray, Velopack hooks. |

Dependency direction: `forge-ui → (IPC client) → forge-daemon → domain crates → forge-store, forge-paths, forge-core`. Domain crates never depend on the UI.

## Key flows

**A turn.** UI sends `send(session, text, mode)` → daemon builds the engine command inside the ProcessFence (project env) → streams events to the hub → UI renders → on exit: checkpoint, verify (typecheck/lint/test if enabled), index sync (debounced), C: watch, events persisted.

**Hydra.** Lead turn calls `subagent_create(role, brief)` via MCP → daemon creates a worktree + head session per pair rules → head streams into its own window → lead `wait`s or keeps working → `merge` applies the head's diff to the lead's checkout as uncommitted changes.

**Artifacts edit.** Agent calls `canvas_tree(board)` (compact summary) → `canvas_patch(board, edits[])` → daemon validates and writes the file → file watcher → web view hot-swaps that artboard → UI shows the edit's token cost.

## Performance budgets
- Cold start to first frame < 400 ms; idle CPU ≈ 0 (egui repaints only on events/animation).
- Long lists (sessions, transcript, files, logs) are virtualized from day one.
- Daemon idle RSS < 60 MB; UI < 150 MB with a project open.
- Event fan-out < 5 ms; stream parse off the UI thread.

## Platform notes
- Windows: named pipes, ConPTY via `portable-pty`, WebView2 via `wry`, MSVC target.
- macOS: Unix sockets, WKWebView via `wry`, universal binary (arm64 + x86_64) in CI.
