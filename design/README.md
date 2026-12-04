# Design

## Canvases (the approved UI)
Live canvas (owner-only): https://claude.ai/artifact/DfEBHYh7qq8A6qHYGe45Lw

`canvases/` holds the source of every screen as HTML artboards (`*.dc.html`) plus `canvas.json` (layout). They need the canvas runtime to render, but the HTML is a precise spec: read it for layout, sizes, colours, copy and states. To get PNGs for side-by-side comparison, open the live canvas and use Share › Export, then save them to `design/canvases/png/`.

| File | Screen | PRODUCT.md |
|---|---|---|
| `Main.dc.html` | Code › Agentic mode (sessions, lead chat, composer, live head windows) | §2 |
| `IDE.dc.html` | Code › IDE mode (explorer, editor, terminal, Agent \| Heads) | §3 |
| `Planner.dc.html` | Project › Planner board | §5 |
| `Browser.dc.html` | Agent browser (live, take over, devices, steps) | §6 |
| `Artifacts.dc.html` | Project › Artifacts live canvas | §7 |
| `Evidence.dc.html` | Project › Evidence + REA | §8 |
| `SEO.dc.html` | SEO app | §9 |
| `Automations.dc.html` | Automations app (Release to production example) | §10 |
| `SettingsAppearance.dc.html` | Settings › Appearance (themes, icons) | §11 |
| `SettingsRemote.dc.html` | Settings › Remote access | §12 |
| `ProjectMenu.dc.html` | Project switcher menu | §1 |
| `AgentPicker.dc.html` | Composer agent chip, Single agent / Hydra tabs (approved Proposal A, D130; live canvas https://claude.ai/artifact/VgwoYQLayesMh8EYKraN9p) | §2 |
| `AgentPickerV2.dc.html` | Agent picker v2: engine, then model (name + ID, search), then effort, list source and "Update model lists" switch; supersedes the Single agent tab of `AgentPicker.dc.html` (approved Proposal A, D135; live canvas https://claude.ai/artifact/Wc1UcSryMLwX1XWw2ow69n) | §2 |
| `AgentPickerV3.dc.html` | Agent picker v3: every installed agent (native Claude Code / Codex + ACP agents), "More agents" from the ACP registry with the reason each isn't usable, "Add agent by command…", the agent's models, efforts and extra selects; the composer's mode segment shows the picked agent's own modes; supersedes the engine list of `AgentPickerV2.dc.html` (approved Proposal D, D145; artifact efbc58b2) | §2 |
| `Phone.dc.html` | Phone remote (390 × 844) | §12 |
| `LogoFinal.dc.html` | Logo sheet | §15 |

Notes:
- Sample sessions, logs and numbers in the canvases are illustrative. SEO metrics are intentionally "—" until connected.
- Colours/sizes: `docs/DESIGN.md`.

## Logo
`logo/forge-logo.svg` (full), `logo/forge-logo-small.svg` (≤ 32 px), `logo/forge-logo-mono.svg` (one colour, `currentColor`), `logo/forge.ico` (Windows, 16–256), `logo/forge-*.png` (16–1024; build macOS `.icns` from these).
