# Code-index benchmark

Built in M6 (`crates/forge-bench`), used in M16 to decide whether the 3D LOD index replaces CodeGraph.

## Setup
- **Repos (3–5):** `nedware-v2` (Next.js), a mid-size Rust repo (Forge itself once it has grown), a large TypeScript repo (e.g. TreeBoss — read-only use for measuring), plus one the user picks.
- **Tasks (20–30 per repo):** mix of questions ("where is auth handled?"), small fixes, feature slices and refactors. Each task has a checker: a test that must pass, or a list of facts the answer must contain (file:line).
- **Arms:** `none` (grep + reads), `codegraph`, `index3d`.
- **Engine:** headless Claude Code (same model and effort for all arms), fresh isolated home per run (inside `.tmp`, never the user's real config), **3 runs per task per arm**.

## Measured per run
input/output tokens, cost, tool calls, file reads, wall time, correctness (pass/fail + partial score), retries.

## Report
`bench/reports/<date>.md` with per-repo and overall medians, the spread across runs, and the tasks where arms disagree. Raw JSON beside it.

## Decision rule
`index3d` becomes the default when, against `codegraph`: median tokens and time are lower, correctness is equal or better, and no task category gets worse by more than 5%. Otherwise keep CodeGraph and iterate.

## Reference
CodeGraph's own published method uses headless Claude Code on seven repos and reports fewer tool calls, fewer tokens and faster runs with the index; use the same style so the numbers are comparable.
