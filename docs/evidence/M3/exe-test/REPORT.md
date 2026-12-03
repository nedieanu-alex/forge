# Forge M3 executable verification

**Verdict: FAIL.** The real Windows app was exercised on the approved scratch project. Core Ask and Plan flows worked, but rename froze the app, the transcript did not survive restart, and the window did not match the approved frameless design. The provider session limit prevented a successful Build/Stop/Rewind-with-edits check.

## Run details

- Baseline: `aba47cf` (branch had no local commits; `git merge --ff-only main` reported already up to date).
- Built `G:\Forge\target\release\forge.exe` with `. ./scripts/forge-env.sh && cargo build --release -p forge-app`.
- Project fixture: `G:\Forge\.tmp\m3exe\proj`, branch `master`, initial commit `5eb685b`; `hello.txt` initially contained `hello`.
- Two app launches used for first run and persistence check. One spare launch was used to recover UI access after minimizing. App closed and daemon stop command run.
- The requested PNG evidence could not be saved: Snipping Tool output captured the TreeBoss surface rather than Forge. That invalid image was removed. Thus no screenshot filenames are claimed below.
- Docs reviewed: `docs/PRODUCT.md` §1–2; `docs/plans/M3-agentic.md` §3 and §6; `docs/ROADMAP.md` M3 block; `design/canvases/Main.dc.html`; `docs/screens/m3-agentic-sample.png`.

## Steps

| # | Result | Evidence |
|---|---|---|
| 1. Window | FAIL — native Windows titlebar and the in-app toolbar both appeared. Minimize/maximize controls responded. Drag, double-click, edge resize and custom close behavior were not fully verified. | No valid PNG saved. |
| 2. Empty states | PASS — no-project copy and Heads empty-state copy appeared. The first line ended in a period, matching the plan's text. | No valid PNG saved. |
| 3. Open project | PASS — native picker accepted the typed scratch path; project chip became `proj`, branch chip `master`. | No valid PNG saved. |
| 4. New session/composer | PARTIAL — blank transcript, Build/Plan/Ask, `+`, `⋯`, Claude and Agent chips appeared. `+` and session menus opened. No effort picker was visible; engine picker showed no usable engine/model choices despite installed CLIs. | No valid PNG saved. |
| 5. Claude Ask | PARTIAL — response streamed and cost footer appeared (`Ask · claude · haiku · 6 in · 821 out · $0.2084`); project remained clean. The answer was much longer than the one-sentence request. | No valid PNG saved. |
| 6. Plan | PASS — plan card with three steps and Approve appeared; files stayed unchanged. | No valid PNG saved. |
| 7. Approve/Build | FAIL — approval started the Build attempt, which ended with “You've hit your session limit · resets 4:50am (Europe/Bucharest)”. No edit or successful grouped Build tool line occurred. A checkpoint row appeared after the failed turn. | No valid PNG saved. |
| 8. Stop | PARTIAL — unable to start a longer Build because the provider limit had been reached, so Stop/interrupted behavior was not exercised. | No valid PNG saved. |
| 9. Rewind | PARTIAL — rewind confirmation appeared and was accepted. No successful file edit existed to restore. `hello.txt` remained `hello`; `git status` was clean on `master`, with only the initial commit. | No valid PNG saved. |
| 10. Sessions | FAIL — session creation and name filtering worked. Rename via `⋯` → Rename, typing a title and pressing Enter made Forge stop responding. Delete confirmation appeared and was confirmed after restart. | No valid PNG saved. |
| 11. Restart persistence | FAIL — project, sessions and checkpoint metadata persisted, but the transcript reopened empty instead of showing the prior Ask/Plan messages. | No valid PNG saved. |
| 12. Codex/OpenCode | PARTIAL — `codex.exe` and `opencode.exe` were found on PATH, but no turns were run: the provider limit was reached and the launch cap was exhausted. Cursor agent was not found. | No valid PNG saved. |
| 13. Visual comparison | FAIL — double titlebar contradicts the frameless 40 px titlebar in D66/canvas. At restored smaller size, center/right content was clipped. Composer lacked visible effort/model choices; most of the dark palette and three-pane arrangement were close to the canvas. | No valid PNG saved. |

## Defects and limitations

1. **Rename freezes the app.** Expected: session rename commits on Enter per the sessions flow. Reproduce: create/select a session → `⋯` → Rename → type a new title → Enter. The text field remained active and Forge became “Not Responding”; it had to be force-stopped after graceful close attempts failed.
2. **Transcript missing after restart.** Expected: session transcript is still present after restart (M3 persistence flow). Reproduce: run Ask and Plan in the project, close/reopen Forge with the same data directory, select the session. Project/session/checkpoint metadata appeared, but the transcript was blank.
3. **Window has two titlebars.** Expected: one frameless merged 40 px titlebar (M3 plan §3, D66, canvas). Observed OS titlebar above a separate in-app toolbar on both runs.
4. **Composer selection controls are incomplete or inaccessible.** Expected: engine/model rows for detected CLIs, disabled “Not installed” entries, and an effort picker (M3 plan §6). Claude chip's picker had no visible choices; no effort picker appeared. Codex/OpenCode were present on PATH, Cursor agent absent.
5. **Narrow restored window clips content.** Expected: usable responsive layout. At approximately 960×630 after restoring from maximized, center/right panels overflowed/clipped.
6. **Build, Stop, and rewind-after-edit remain unverified.** Provider returned a session-limit message before writing. This is an external engine limit observed during the test, not evidence that Forge's successful Build path is broken. No successful Build tool grouping or actual file restore was observed.

## C: watch and process cleanup

- Before/after `scripts/c-watch.ps1 snapshot` counts were both 19,112 rows, with one access-denied item skipped each time.
- Diff: zero new files, zero removed files, seven changed paths outside the script's noise list, twelve explained changes. The seven were directory modification times for `.codex`, `.grok`, `AppData\Local\Packages`, `Temp\devin.exe-overflows`, `Temp\DiagOutputDir\RdClientAutoTrace`, `Roaming\UnityHub`, and the same-size `Temp\.ses` file. Their cause is unknown; no new C: files were reported.
- No console/cmd window was observed during the engine turns or UI work.
- `forge.exe doctor --data-dir G:\Forge\.tmp\m3exe\data` reported daemon not running and store quick check yes; the daemon stop command reported `daemon stopped`.

## Commands and output tails

- `. ./scripts/forge-env.sh && cargo build --release -p forge-app` — `Finished release profile ... in 0.43s`.
- `G:\Forge\target\release\forge.exe --help` — showed `--data-dir`, `--screenshot`, `--exit-after-frames`, and daemon command.
- `G:\Forge\target\release\forge.exe daemon --help` — showed `--stop`.
- `G:\Forge\target\release\forge.exe doctor --data-dir G:\Forge\.tmp\m3exe\data` — `daemon not running`; `quick check yes`; `result: problems` (doctor's overall status despite clean check).
- Project `git status --short --branch` — `## master`; `git log -1 --oneline` — `5eb685b Initial fixture`; `hello.txt` still `hello`.
- `c-watch.ps1 diff m3-before m3-after` — `NEW 0 REMOVED 0 CHANGED 7 EXPLAINED 12`; returned 1 due unexplained changed paths.
- `forge.exe daemon --stop --data-dir G:\Forge\.tmp\m3exe\data` — `daemon stopped`.
