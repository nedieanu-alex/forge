# Decisions

Short records of what was decided and why. Add a new entry when something changes; don't rewrite old ones.

| # | Decision | Why |
|---|---|---|
| D1 | Name **Forge** (was "Morpheus" while designing). | Simple, punchy, says "you build here". |
| D2 | **Full Rust**, UI in **egui/eframe**. | Fast, small (Strux/Specframe prove it on the user's PC, incl. Zed themes), stable API. GPUI considered; rejected for size and pre-1.0 churn. |
| D3 | Web content only where needed: `wry` (system web view) for the artifacts canvas/previews; Chrome for Testing via CDP (`chromey`) for the agent browser. | Real rendering fidelity and speed; DevTools for agents. |
| D4 | **Local-first**: no Forge cloud, accounts or telemetry; engines are the user's installed CLIs; keys only if the user adds them. | User requirement; same as TreeBoss/Strux. |
| D5 | **Nothing on C:** unless the user chooses; per-project `.forge/`; ProcessFence; Install map; C: watch. | User requirement (see `LOCAL-FIRST.md`). |
| D6 | Nothing downloaded by default; update checks only when enabled. | User requirement. |
| D7 | Storage: SQLite via `rusqlite` behind a `Store` trait; Turso later. | Turso (Rust SQLite rewrite) is file-compatible but pre-1.0; a single daemon writer doesn't need concurrent writes yet. Swapping later needs no migration. |
| D8 | Code index: CodeGraph (MIT, external, on demand, auto-sync) behind an `Index` trait; 3D LOD index replaces it only after winning the benchmark. | Proven token/tool-call savings now; room for the user's own idea. |
| D9 | Hydra model: lead spawns heads via MCP tools; heads in git worktrees; merge as uncommitted changes. User never spawns heads by hand. | Safety and clarity; matches TreeBoss/Strux behaviour the user likes. |
| D10 | SEO and Automations are separate apps in the title-bar switch, also shown filtered inside a project/site. | Real workflows cross code, server and SEO. |
| D11 | Automations as YAML files; step types script/agent/gate/git/deploy/browser/SEO; declared permissions. | Readable, versionable, cheap (scripts cost no tokens), safe. |
| D12 | Remote access: Off/LAN/Tailscale, QR pairing, default-deny policy; no relay of ours. | Local-first; secure. |
| D13 | Installer: Velopack (Setup `--installto` + MSI folder picker; .dmg on macOS); unsigned builds are acceptable. | Small delta updates; user chooses the folder; user is the main user. |
| D14 | Evidence via REA (MIT) as an MCP server; Evidence code is ours. | Same capability as TreeBoss without copying its code. |
| D15 | Logo: molten anvil with three sparks, no outer glow; one-colour fallback. Brand orange `#FF5A1F`. | Chosen by the user; crisp in the Windows taskbar. |
| D16 | Default Lead: Claude Opus 5.5, effort high; subagent roster in `AGENT-TEAM.md`. | Strong planner/reviewer; cheaper models for scoped work. |
