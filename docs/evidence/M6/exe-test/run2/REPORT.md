# Forge M4–M6 executable checkpoint rerun

**Result: PASS+NOTES** — the editor save/conflict fixes, change gutters, green Cargo status, Hydra head workflow, Ask footer, index popup, and source-control stage/commit path were exercised on the release `forge.exe`. The Diff action after heads closed did not visibly open a diff. The C-watch interval had three unexplained C: directory timestamp changes. A brief mistaken cargo invocation before the C-watch baseline means this run cannot certify that `G:\rust` was untouched for the entire session.

## Setup

- Synced the test worktree with `main`; `git log -1` was `43e2363 Fix pair sessions leading with the session engine instead of the recipe lead`.
- Read the prior checkpoint report at `G:\Forge\docs\evidence\M6\exe-test\REPORT.md`.
- Built the real app from `G:\Forge` with `G:\Forge\scripts\forge-env.ps1 -TargetDir G:\Forge\target\wt-ckpt2`; `where.exe cargo` resolved to `G:\Forge\.toolchain\cargo\bin\cargo.exe`.
- `cargo build --release -p forge-app` succeeded; tail: `Finished release profile [optimized] target(s) in 2m 39s`. Executable: `G:\Forge\target\wt-ckpt2\release\forge.exe`.
- **Setup caveat:** an initial invocation was made before bypassing the local PowerShell execution policy. It resolved Cargo to `G:\rust\cargo\bin\cargo.exe`; I interrupted it shortly after it started. C-watch baseline `ckpt2-before` was taken afterwards, so no complete before/after record exists for that brief interval.
- Created the fixture manually at `G:\Forge\.tmp\ckpt2\proj`, with an empty `[workspace]`, and used fresh data at `G:\Forge\.tmp\ckpt2\data`. The fixture began on `master`, HEAD `24a4d7cd42cb9897f464516559df5bde90c303a9`.
- Launched Forge twice (within the 3-launch cap). Closed the GUI with its close button and ran `forge.exe daemon --stop --data-dir G:\Forge\.tmp\ckpt2\data` (output: `daemon stopped`). No console window was observed.

## Checkpoint results

| Check | Result | Runtime evidence |
|---|---|---|
| IDE edit and Ctrl+S | **PASS** | Appended `// manual checkpoint edit`, pressed Ctrl+S, read the line from disk, and observed the tab become clean. |
| Clean-buffer external change | **PASS** | Appended a disk change externally; the open editor refreshed in about 1.5 s. A mixed-line-ending warning appeared during the first append and disappeared after normalizing the fixture file to CRLF. |
| Dirty-buffer external conflict | **PASS** | With a dirty local edit, appended another disk change externally. The conflict bar appeared within about 1.6 s and remained after Ctrl+S. Disk retained the external edit and did not silently receive the local dirty edit. Reload then restored the disk version. |
| Build-turn and user gutter marks | **PASS** | A Codex Build turn appended `// agent checkpoint edit`; the editor showed a green mark. A subsequent user edit showed an amber mark. See `02-gutter-terminal.png`. |
| Integrated terminal Cargo colors | **PASS** | `where.exe cargo` and `$env:CARGO_HOME` showed Forge's toolchain paths. `cargo build --offline` printed `Compiling ckpt v0.1.0` and `Finished dev profile` in green. See `01-terminal-build.png`. |
| Hydra Claude lead and paired heads | **PASS** | Selected `Opus leads Codex ×2`; transcript identified Claude as lead. Two cards appeared with live `Now:` activity, +/− counts, and worktree paths under `proj/.forge/worktrees/`. Interrupted Head 2, saw paused notice, resumed by Message, and saw it return to running. |
| Hydra merge and project state | **PASS** | Lead merged `src/lib.rs`; it contains `add` and a unit test. Root fixture showed uncommitted `src/main.rs`, `Cargo.lock`, and `src/lib.rs`; branch was `master`, HEAD still the original fixture commit at that point. Both head worktrees were cleaned up. |
| Hydra Diff view | **PARTIAL** | Clicked Diff after both cards had closed; no diff view became visible. This post-close attempt does not establish whether Diff works for active heads. See `04-hydra-merged.png`. |
| Agentic Ask and cost footer | **PASS** | Claude Haiku answered `4`; footer showed `Ask · claude · haiku · 2 in · 3 out · $0.1791`. See `07-ask-cost.png`. |
| Source-control stage hunk and commit | **PASS** | Opened the changed-file diff, staged the `src/main.rs` hunk, and committed with message `checkpoint stage hunk commit`. UI then showed two untracked files and no staged/unstaged text changes. Shell confirmed commit `93e3171`; I reset only the disposable fixture's branch back to its original HEAD with `--mixed`, preserving working-tree edits. Final fixture: `master`, original HEAD, `M src/main.rs`, `?? Cargo.lock`, `?? src/lib.rs`. See `05-scm-commit.png`. |
| Index chip popup | **PASS** | Popup stated “CodeGraph is not installed” and offered install; no install action was taken. See `06-index-popup.png`. |

## Defects and limits

1. No targeted M4–M6 defect was reproduced in the IDE save, external conflict, gutter, terminal color, Hydra head/merge, Ask, or source-control checks.
2. Diff did not visibly open after the heads had closed. Expected for a successful check: a visible head diff. This is a limited observation, not a confirmed active-head Diff defect.
3. C-watch `ckpt2-before` → `ckpt2-after` reported `NEW 0, REMOVED 0, CHANGED 3`, with 11 explained rows and three unexplained C: directory mtime changes: `C:\Users\andu0\.codex`, `C:\Users\andu0\AppData\Local\Packages`, and `C:\Users\andu0\AppData\Local\Temp\devin.exe-overflows`. No `G:\rust` rows changed during this measured interval. Because the baseline followed the initial wrong-Cargo attempt, do not interpret this as proof that `G:\rust` was untouched for the full session.
4. Forge's `G:\Forge\Cargo.toml` and `Cargo.lock` remained unchanged (`git status --short Cargo.toml Cargo.lock` returned no rows). The initial mistaken Cargo invocation did resolve through `G:\rust`; I did not attempt to restore or alter that user toolchain.
5. REA inspection was attempted and recorded in investigation `inv_d336e9e71a`. `open_binary` saved executable evidence `e_68c542d08c` (PE x86_64, SHA-256 `6522216d…`). `binary_overview` could not run because Ghidra was unavailable and Hopper/IDA providers were unsupported or unconfigured on this Windows host (`e_03b8168324`). The native UI scenario provider also reported unsupported macOS (`e_9d2ef02730`). Runtime observations are therefore from the live Forge window and saved screenshots, not disassembly.
6. No provider rate limit occurred. Claude was confirmed as the Hydra lead. The lead reported that the two workers were Codex; both completed and merged.

## Evidence files

- `01-terminal-build.png` — Forge IDE, green agent/user gutter marks, and green offline Cargo output.
- `02-gutter-terminal.png` — gutter marks and terminal output.
- `03-hydra-live.png` — two Hydra head cards with live activity and counters.
- `04-hydra-merged.png` — closed head cards and attempted Diff control.
- `05-scm-commit.png` — Source Control after staging/commit.
- `06-index-popup.png` — index status popup; no install performed.
- `07-ask-cost.png` — Claude Ask answer and cost footer.

Investigation: `inv_d336e9e71a`. Saved runtime screenshots/observations: `e_798659bf92`; findings: `e_c70e11f860`, `e_224a9029bc`.
