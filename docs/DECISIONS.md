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
| D17 | Toolchain pinned to **1.100.1** (`rust-toolchain.toml`); MSRV is the same pin. | Same compiler locally and in CI; a bump is deliberate, not drift from `stable`. |
| D18 | Renderer **wgpu**: DX12 only on Windows, Metal only on macOS; no Vulkan/GL probing. `WGPU_BACKEND` overrides for diagnosis. | One API per OS starts faster and avoids Vulkan overlay layers; the override helps diagnose GPU-less runners. |
| D19 | No `--data-dir` → logs to stderr only and writes no files. The first-run data-folder picker comes in M1. | No AppData fallback (LOCAL-FIRST); nothing is written before the user picks a folder. |
| D20 | Env is set by dot-sourcing `scripts/forge-env.ps1` / `forge-env.sh`, not by `.claude/settings.json` `env` alone. Bash agents source the `.sh`; never use `/tmp`. | Claude Code's `env` does not override variables the PC already sets (`CARGO_HOME`, `RUSTUP_HOME`, `TEMP` kept the user's values). Git Bash maps `/tmp` to C:. |
| D21 | Fonts embedded: Inter 400 and 600, JetBrains Mono 400 (all OFL). egui's default and system fonts are off. Inter 500 and Geist are added only when a screen uses them. | Looks like the canvas with no run-time font fetch and no unused weights. |
| D22 | M0 keeps the **native OS title bar**, set dark (`SetTheme(Dark)`), above our 40 px bar. The user wants one merged bar, so frameless custom chrome is planned for M3. | OS window controls, snap and resize for now. The double bar is a known look issue the user has noted. |
| D23 | **No console windows, ever**: `windows_subsystem = "windows"` in every profile. From M1, every child process on Windows starts with `CREATE_NO_WINDOW` via ProcessFence. `--help` and CLI errors print nowhere on Windows for now; attaching to the parent console is M1 CLI work. | The user does not want console windows. `tests/gui_subsystem.rs` checks the built exe. |
| D24 | Startup budget gap: ARCHITECTURE sets cold start to first frame < 400 ms. On the dev PC (dual GPU) the first ui pass is above that. Accepted for M0; revisit in a performance pass. | About 490 ms on the dev PC, most of it the GPU driver creating a DX12 device per adapter (~315 ms); our own code is ~3 ms. Idle memory ~220 MB, mostly driver. Numbers: `docs/evidence/M0/startup.txt`. |
| D25 | GPU driver shader caches (e.g. `%LocalAppData%\NVIDIA\DXCache`) are an approved exception to "nothing on C:". They are in LOCAL-FIRST and in `c-watch-noise.txt`. | Forge cannot move them; the driver owns them (user-approved, plan Q6). |
| D26 | **CI is manual-only for now** (user, 2026-12-02): `.github/workflows/ci.yml` runs only on `workflow_dispatch`, not on push or pull request. Milestones are accepted on local checks (fmt, clippy, nextest, deny) and local evidence. macOS is built and checked only when CI is run by hand or a Mac is available. | The user does not want CI pipelines running now. The workflow stays so macOS proof can be run on demand. |
