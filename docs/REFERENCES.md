# References

Study behaviour and docs; **never copy source** from TreeBoss, Strux, Specframe or Anthropic's canvas (see CLAUDE.md rule 5).

## The user's friend's apps (behaviour reference only)
- **TreeBoss** — https://github.com/marius-pieptea/treeboss (PolyForm Shield 1.0.0: no competing products, no copying). Best references: `docs/GUIDE.md` (Hydra, the composer, Ask mode, checkpoints, Evidence, REA, CodeGraph, safety model), `docs/REMOTE.md` (remote access security model), `docs/ARCHITECTURE.md`. The user contributes to it and uses it daily.
- **Strux** — `G:\Strux\strux.exe` (binary only; Rust + egui 0.31, tokio, keyring). Reference for: IDE + Agents layouts, Settings pages (Agent tools, CodeGraph auto-indexing, Plan usage rings, Hydra recipes, Agents, Memories, MCP, Vault, Browser), Zed theme/icon store, CLI tools downloaded from GitHub releases.
- **Specframe** — `G:\Strux\Specframe\specframe.exe` (Rust + egui 0.32 + wry; local MCP server on port 29980). Reference for the Artifacts canvas: compact tree summaries (`get_basic_info`, `get_tree_summary`), targeted edits (`update_styles`, `set_text_content`, `move_nodes`), skeleton blocks (`insert_blocks`), guides on demand (`get_guide`), live mode, prototype + handoff export.

## Design
- Live canvas (owner-only): https://claude.ai/artifact/DfEBHYh7qq8A6qHYGe45Lw — same screens as `design/canvases/`.
- Logo files: `design/logo/`.

## Libraries and tools (allowed)
| What | Link | Notes |
|---|---|---|
| egui / eframe | https://github.com/emilk/egui | UI (MIT/Apache) |
| wry | https://github.com/tauri-apps/wry | system web view for the canvas |
| tokio-tungstenite | https://docs.rs/tokio-tungstenite | WebSocket transport under Forge's own thin CDP client (D124; `chromey` was evaluated and not used) |
| rusqlite | https://docs.rs/rusqlite | SQLite (bundled) |
| Turso | https://github.com/tursodatabase/turso | future store option (Rust SQLite rewrite, MIT) |
| gix | https://github.com/GitoxideLabs/gitoxide | git |
| portable-pty | https://docs.rs/portable-pty | terminals |
| notify | https://docs.rs/notify | file watching |
| tree-sitter | https://tree-sitter.github.io | parsing, highlighting, index |
| Velopack | https://docs.velopack.io | installer + updates (`--installto`, MSI folder picker) |
| CodeGraph | https://github.com/colbymchenry/codegraph | code index (MIT), external binary |
| REA | https://github.com/morluto/rea | reverse-engineering MCP (MIT), `rea-agents` |
| android-emulator crate | https://docs.rs/android-emulator | emulator gRPC control |
| idb | https://github.com/facebook/idb | iOS Simulator control (macOS) |
| Zed themes | https://zed.dev/extensions | theme + icon-theme JSON |
| Claude Code subagents | https://code.claude.com/docs/en/sub-agents | agent file format |
