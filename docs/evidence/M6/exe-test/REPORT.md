# Forge M3–M6 executable checkpoint report

**Result: FAIL** — the primary Agentic flow, restart, source control, and the M6 cancel-only check worked. The IDE editor did not save with Ctrl+S, did not show an external-change conflict bar, did not show the expected agent/user gutter marks, and the real Cargo output had no green status color. Hydra could not create heads because the MCP approval tool was unavailable.

## Setup and run

- Synced with `main`; `git log -1` was `e1e3710`.
- Built `forge-app` in `G:\Forge\target\wt-ckpt` after sourcing `G:\Forge\scripts\forge-env.ps1`. Verified `cargo` resolved to `G:\Forge\.toolchain\cargo\bin\cargo.exe`.
- Build command: `cargo build --release -p forge-app` → exit 0; tail: `Finished release profile [optimized] target(s) in 2m 34s`.
- Fixture: `G:\Forge\.tmp\ckpt\proj`, Rust `ckpt` crate on branch `master`; data directory: `G:\Forge\.tmp\ckpt\data`. The fixture had no dependencies; `cargo build --offline` made no downloads.
- Launched the GUI three times, within the limit. Each launch used `G:\Forge\target\wt-ckpt\release\forge.exe --data-dir G:\Forge\.tmp\ckpt\data`. Closed each from Forge’s close control; stopped the daemon with `forge.exe daemon --stop --data-dir …`.
- Screenshots are 1440×900 crops of the Forge window, captured with `System.Drawing`/`CopyFromScreen`; each PNG opened as a valid image and shows Forge.
- REA tools were not available in this session. No binary analysis was possible; runtime observations below are from the live app.

## Step results

| Area | Result | Evidence and observations |
|---|---|---|
| A. Agentic setup | **PASS** | One Forge title bar; opened `proj`, created a session. Engine picker listed Claude 2.1.280, Codex 0.165.0, OpenCode 2.2.5, and Cursor as not installed. Effort picker offered low through xhigh. See `01-session.png`. |
| A. Ask and cost | **PASS / PARTIAL** | Claude Haiku answered the one-sentence question. Footer: `4 in · 533 out · $0.1973`; see `02-ask.png`. The store has `cost_usd_micros=197279` ($0.197279, rounded to the footer). Neither the DB event payloads nor data-folder logs contained Claude’s raw `total_cost_usd`, so equality to that raw field could not be established. |
| A. Plan → Approve → Build | **PASS** | Codex produced a 3-step plan; approval immediately started Build. Build added `checkpoint verified` as line 2 of `README.md`; on-disk read confirmed the line and git showed `M README.md`. See `03-build.png`. |
| A. Stop and rewind | **PASS** | Stop showed `Interrupted` (`04-stopped.png`). Rewind to checkpoint 2 removed the Build’s README edit; the transcript showed `Rewound to checkpoint 2 · 1 paths restored`, and disk read returned only `# ckpt`. See `10-restart.png` for the rewind notices. |
| A. Restart persistence | **PASS** | After closing and relaunching with the same data directory, Forge restored project `proj`, selected session, Ask footer, approved Plan, Build response, interruption, rewind notices, and Hydra transcript. See `10-restart.png`. |
| B. Explorer and editor | **PARTIAL** | IDE showed Explorer, opened `src/main.rs`, and kept Agent transcript at right. File rows showed git state. Typing into the editor made the tab dirty, but Ctrl+S left the disk file unchanged and the dirty dot remained. See `05-ide-conflict.png` and `11-gutter-marks.png`. |
| B. External change conflict | **FAIL** | With an unsaved editor buffer, appended `// external change` to `src/main.rs` externally and waited; the editor kept its stale buffer and showed no conflict bar, including after Ctrl+S. The external text was visible in the source-control diff. See `05-ide-conflict.png`. |
| B. Terminal tabs and Cargo output | **PARTIAL / FAIL** | The integrated terminal accepted `cargo build --offline`; output showed `Compiling ckpt v0.1.0` and `Finished dev profile` in the Forge panel. The screenshot had no green pixels in the relevant text regions, so the expected green Cargo status text was absent. A second PowerShell terminal tab opened. See `07-terminal-build.png`. |
| B. Run dev | **PARTIAL** | `Run dev` ran the Rust project (`cargo run` detection); terminal showed the executable path, `Hello, world!`, and exit code 0. The Stop dev control appeared while it ran, but the fixture exits immediately, so a persistent server could not be stopped. |
| B. Source control | **PASS** | Source Control showed the changed file diff; Stage staged one hunk; a commit with message `checkpoint stage commit` succeeded. The fixture returned to clean status. Branch picker listed `master`. See `06-branch-picker.png`. |
| B. Agent/user gutter marks | **FAIL** | After the agent Build wrote untracked `src/lib.rs`, and after a manual editor change to `src/main.rs`, neither file showed the expected green agent or amber user gutter bars. See `11-gutter-marks.png`. |
| C. Hydra | **PARTIAL — blocked** | Selected `Opus leads Codex ×2`. The lead reported: “Forge’s subagent tools rejected both head creation calls because they require approval, and approval is unavailable.” Heads stayed at `0 running · 0 waiting`; the lead then wrote `src/lib.rs` directly in the main project, so no head worktrees, head Diff/Open/Interrupt, or head merge were available. The file contains `add` and a unit test and remains uncommitted. No provider rate limit was hit. See `09-hydra-blocked.png`. |
| D. CodeGraph status and dialog | **PASS / PARTIAL** | Status showed Index off / CodeGraph not installed. Dialog showed CodeGraph 1.6.7, MIT, 54 MB, GitHub source, and the data-folder destination. I opened the native folder picker, then canceled without installing; I could not drive the native child far enough to select C: and verify the C: warning. See `08-index-dialog.png`. |
| D. No download | **PASS** | Install was canceled; no network prompt appeared and no files were present under `data\tools` (the `npm` and `pipx` folders were empty). |
| E. Canvas comparison | **PARTIAL** | The live shell uses the canvas’s 40 px Forge bar, dark palette, session rail, central transcript/composer, and right Heads pane. IDE keeps Explorer/editor, bottom terminal tabs, and right Agent pane. The approved M4 canvas shows populated head cards and live stats; this run showed an empty Heads pane because head creation was blocked. The source-control panel and CodeGraph dialog followed the same dark component styling; the C: warning state was not reached. |

## Defects reproduced

1. **IDE Ctrl+S does not save the editor buffer.** Open `src/main.rs`, append `// manual checkpoint edit`, press Ctrl+S. The tab remains dirty; reading the disk file does not show the appended line. Expected: Ctrl+S saves the file. Screens: `05-ide-conflict.png`, `11-gutter-marks.png`.
2. **External edits do not produce the conflict bar.** With that editor buffer dirty, append `// external change` to the file outside Forge and wait, then press Ctrl+S. The editor remains stale and no conflict bar appears. Expected: M5’s conflict-safe save warns about the changed disk version. Screen: `05-ide-conflict.png`.
3. **Agent and user gutter marks are absent.** After a Build creates `src/lib.rs` and a user edits `src/main.rs`, neither editor view displays the expected green/amber line marks. Expected: M5 marks agent edits green and user edits amber. Screen: `11-gutter-marks.png`.
4. **Real Cargo status text is not green.** Run `cargo build --offline` in the integrated terminal. The `Compiling` and `Finished` output appears without the expected green coloring. Expected: green Cargo status output in the terminal. Screen: `07-terminal-build.png`.

The Hydra outcome is a run limitation rather than a reproduced Forge defect: the configured tool explicitly required approval, but this run had no approval path. No live-head behavior can be claimed from it.

## Console, C: watch, and providers

- **Console window:** none observed. The PowerShell terminal remained inside Forge; no separate console window appeared during the three launches or Build turns.
- **C: watch:** `snapshot ckpt-before` / `snapshot ckpt-after` → NEW 0, REMOVED 0, CHANGED 7. Five changed C: directory mtimes outside the noise list were `.codex`, `.grok`, `AppData\Local\Packages`, `Temp\devin.exe-overflows`, and `AppData\Roaming\UnityHub`; the snapshots do not establish which process changed them. Two more changed rows were `G:\rust\cargo` and `G:\rust\cargo\.global-cache`. The latter changed while the integrated terminal ran Cargo; Forge had been launched without the Forge environment in its parent, so this is likely from that terminal invocation. This was an environment mistake: the terminal Cargo invocation changed the user’s `G:\rust` cache. I did not restore it or run further commands against it. Noise-explained rows included Claude and GPU-driver caches.
- **Provider limits:** no Claude or Codex rate limit. Hydra head creation was blocked by unavailable approval as described above.
- **Ask cost:** Forge’s normalized stored amount is 197279 microdollars and rounds to `$0.1973`; raw Claude `total_cost_usd` was not retained in the data store/logs.

## Evidence and screenshots

Investigation: `inv_b7b64263e0`. Saved runtime evidence: `e_631d363e79` and `e_f8dc9065a3`; findings: `e_d3f34c58f7`, `e_03f92c6a47`, `e_5f9f8fb613`, `e_e208c2f970`.

- `01-session.png` — session and composer.
- `02-ask.png` — Claude Ask response and cost footer.
- `03-build.png` — approved plan and Build result.
- `04-stopped.png` — interrupted Build.
- `05-ide-conflict.png` — IDE editor with unsaved buffer and no conflict bar.
- `06-branch-picker.png` — source-control branch picker.
- `07-terminal-build.png` — Cargo output in integrated terminal.
- `08-index-dialog.png` — CodeGraph install details before cancel.
- `09-hydra-blocked.png` — selected pair, blocked head creation, and no live cards.
- `10-restart.png` — restored project/session transcript and rewind notices.
- `11-gutter-marks.png` — editor after agent and manual edits, without gutter marks.
