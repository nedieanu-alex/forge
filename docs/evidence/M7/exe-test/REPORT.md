# M7 real-executable checkpoint

**Result: PASS+NOTES** — browser entry and the not-installed/install UI were exercised on the release `forge.exe`. Chrome was not installed in Forge's install map; selecting the already extracted folder still prepared a 206 MB download, so it was canceled under the no-download constraint. Live tabs, device presets, agent driving, and durable browser replay are blocked. C-watch recorded unexplained C: changes that cannot be attributed to Forge from this run.

## Setup

- Worktree was already synchronized: `HEAD` and `main` both `7863013` (`7863013134b0ff4d324d6ffc56bd55e8dcdd9d67`); working tree was clean before evidence writing.
- Read `CLAUDE.md`, M7 plan §6, the M7 ROADMAP block, `design/canvases/Browser.dc.html`, `docs/screens/m7-browser.png`, and M6 run2 report.
- Built using Git Bash after sourcing `scripts/forge-env.sh` with target `G:\Forge\target\wt-ckpt2`; `cargo build --release -p forge-app` succeeded in 2m 13s. An initial call to Windows' WSL `bash.exe` stub failed before Cargo because it could not resolve `/g/Forge`; retry with Git for Windows Bash succeeded. The real app was launched from PowerShell after dot-sourcing `G:\Forge\scripts\forge-env.ps1` with execution-policy bypass in that child PowerShell.
- The tested binary was `G:\Forge\target\wt-ckpt2\release\forge.exe`, x86_64 PE, SHA-256 `6522216d17ab5ca6b47458769cdaaa0db90636cd8942b07b7e6701d03142a352` (REA `open_binary`). Deep overview was unavailable: Ghidra was not configured, Hopper is unsupported on Windows, and IDA was not configured. REA native UI capture also reported macOS-only provider support.
- Fixture: `G:\Forge\.tmp\m7-ckpt\site`, manually created git repo on `master` with `index.html` linking to `page2.html` and a button; data directory `G:\Forge\.tmp\m7-ckpt\data`. No `cargo init` used.
- **Launches:** 2 total (limit 3). No Chrome for Testing process was started; no console/cmd window flash was observed. An unrelated existing Google Chrome window remained open and untouched. No browser engine turn was run; engine: none, turns: 0, cost: $0.

## Checkpoint results

| Step | Result | Observation |
|---|---|---|
| 1. Browser entry and canvas comparison | **BLOCKED** | Globe opened Browser view. The title bar showed “Agent browser” and “Agent tabs · 0 | My tabs · 0”. The central view was the not-installed state, so the live address row, page frame, right-side steps panel, and Console/Network/Elements/Recording panes could not be compared. See `01-browser-empty.png`. |
| 2. Install state | **PASS** | Empty state and install dialog appeared. Dialog showed CfT 158.0.8127.107, source URL, and 206 MB download. I chose the existing folder `G:\Forge\.tools\chrome\chrome-for-testing-158.0.8127.107`; the destination was accepted and Install enabled, but the dialog still specified downloading the ZIP. I canceled without confirming. `forge browser status` before and after returned `installed_version: null`, `binary: null`; CLI has only `status` and `install`, with no registration command. Screens: `01-browser-empty.png`, `02-install-dialog.png`, `03-existing-folder-selected.png`, `04-browser-empty-after-cancel.png`. |
| 3. My tab, local page, device presets, console/network | **BLOCKED** | Not run because Forge does not recognize the existing CfT and installing would download. No local server was started. |
| 4. Agent Build turn and controls | **BLOCKED** | No browser tab was available, so no engine turn was submitted; Pause/Resume, Take over/Hand back, Stop, live steps, and LIVE badge were not exercised. |
| 5. Close/relaunch and durable replay | **BLOCKED** | Relaunched once with the same data folder. The `site` project and `master` branch restored; Forge showed no sessions and the Browser view returned to the not-installed state. There were no browser tabs or events to replay. See `05-after-relaunch-empty.png`. |
| 6. C: watch | **FAIL (unattributed changes)** | `c-watch.ps1 diff m7-before m7-after` exited 1: NEW 10, REMOVED 0, CHANGED 3, EXPLAINED 17. New unexplained files were ten JS runtime files under `C:\Users\andu0\AppData\Local\Temp\.tmp8e49lG`; changed unexplained rows were directory mtimes for `C:\Users\andu0\AppData\Local\Packages`, that `.tmp8e49lG` directory, and `C:\Users\andu0\AppData\Local\Temp\devin.exe-overflows`. I cannot attribute these to Forge. Other entries included known GPU cache churn and three GUID temp-file changes explained by the noise file. No `G:\rust` change appeared; no CfT Chrome process was observed. Snapshots/diff: `G:\Forge\.tmp\c-watch\m7-before.tsv`, `m7-after.tsv`, `diff-m7-before-m7-after.txt`. |

## Defects and limits

- No Forge code defect was proved. The sole blocker is the absent install-map entry: choosing the existing folder only fills the destination; registering it requires the install action, which advertises a 206 MB download. I did not press Install.
- C-watch has unexplained C: entries and therefore does not prove a clean C: result. The observed paths and counts are listed above; attribution remains unknown.
- Real browser behavior, engine quota, and durable browser-step replay remain unverified. REA's binary overview and native UI capture were unavailable on this Windows host.
- Forge `Cargo.toml` and `Cargo.lock` remained clean: `git -C G:\Forge status --short Cargo.toml Cargo.lock` returned no rows.

## Evidence files

- `01-browser-empty.png` — initial not-installed state after globe entry.
- `02-install-dialog.png` — install prompt before choosing a destination.
- `03-existing-folder-selected.png` — existing CfT directory selected; download still required.
- `04-browser-empty-after-cancel.png` — empty state after cancel.
- `05-after-relaunch-empty.png` — second launch restored project but had no sessions or browser events.
- `capture.ps1` — captures only the Forge window rectangle for the saved PNGs.

REA evidence was saved in investigation `inv_01d5c99c85`: executable identity `e_e2409a0da0`, unavailable binary overview `e_0f878f49b5`, unavailable native UI capture `e_ae829c3640`; UI/feature findings `e_d71a74f9e7` and `e_1df7ae5daa`.
