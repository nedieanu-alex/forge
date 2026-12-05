# Forge — roadmap

Estimates are in **5-hour Claude Code sessions** (the user's unit). Each milestone ends with its acceptance criteria checked off, local checks green (fmt, clippy, nextest, deny; CI is manual-only for now, D26), and a short note in `docs/CHANGELOG.md`. Do one milestone at a time; ask the user to try it before starting the next one.

Status: ☐ not started · ◐ in progress · ☑ done

| # | Milestone | Sessions | Status |
|---|---|---|---|
| M0 | Bootstrap | 1 | ☑ |
| M1 | Paths, storage, daemon | 2 | ☑ |
| M2 | Engines | 2 | ☑ |
| M3 | Agentic mode UI | 3 | ◐ |
| M4 | Hydra (heads, worktrees, merge) | 3 | ◐ |
| M5 | IDE mode | 3 | ◐ |
| M6 | Code index + benchmark harness | 2 | ◐ |
| M7 | Agent browser | 2 | ◐ |
| M7.5 | Stabilize what exists (fix, finish, measure; user sign-off in the real exe) | 3 | ◐ |
| M8 | Settings, themes, MCP manager, Planner | 2 | ☐ |
| M8.5 | Plugins (manifest, grants, out-of-process runtime, declarative UI; D147) | 2–3 | ☐ |
| M9 | Artifacts (live canvas) | 3 | ☐ |
| M10 | Evidence + REA | 2 | ☐ |
| M11 | SEO app | 3 | ☐ |
| M12 | Automations | 3 | ☐ |
| M13 | Remote access + phone UI | 2 | ☐ |
| M14 | Packaging, updates, doctor | 1 | ☐ |
| M15 | Emulators (Android; iOS on macOS) | 2 | ☐ |
| M16 | 3D LOD index + benchmark vs CodeGraph | 3–4 | ☐ |
| | **Total** | **≈ 45** | |

Dogfooding: from M4 on, use Forge to build Forge where it helps.

**M3–M7 are not done until the user signs them off in the real exe (D131).** The user's first real use (2026-12-03) found broken or missing basics in each; M7.5 fixes them before M8 starts.

◐ on M3–M7 means built and proven by tests on Windows, waiting for the user's own screenshot sign-off (and, for M4–M6, a real-engine run that has not been done yet; for M7, the real-exe checkpoint and the unmeasured real-Chrome latency). Nothing about macOS is proven for any of them.

---

### M0 — Bootstrap
- Rust installed **inside** `G:\Forge\.toolchain` (`rustup-init --no-modify-path`, `RUSTUP_HOME`/`CARGO_HOME` from `.claude/settings.json`). If MSVC Build Tools are missing, stop and ask the user (`docs/LOCAL-FIRST.md`).
- Cargo workspace with all crates from `docs/ARCHITECTURE.md` as empty shells; `rust-toolchain.toml` honoured.
- `cargo fmt`, `clippy -D warnings`, `cargo-nextest` (installed into `.toolchain`), `deny.toml` (licences: allow MIT/Apache-2.0/BSD/ISC/Zlib/MPL-2.0; deny copyleft for linked code).
- GitHub Actions CI: fmt, clippy, nextest on `windows-latest` + `macos-latest`; cache `target`.
- `forge-app` opens an egui window with the title bar (logo from `design/logo/`, app switch, placeholder project menu) and the **Forge Dark** theme tokens from `docs/DESIGN.md`. Window icon = `design/logo/forge.ico` / PNGs.
- `tracing` to a rolling file in a data folder passed by flag (no AppData).
**Accept:** `cargo run -p forge-app` shows the window with logo on both OSes in CI artefacts; CI green; nothing created outside `G:\Forge` (checked with a before/after listing of `%LocalAppData%`, `%AppData%`, `%UserProfile%`).

**Evidence (done 2026-12-02 on Windows; the CI and macOS parts are deferred by D26):**
- Criterion 1 (toolchain): `docs/evidence/M0/toolchain.txt`; PATH unchanged in `docs/evidence/M0/c-watch-S1-S2-installs.txt`. Nothing missing.
- Criterion 2 (workspace): `rust-toolchain.toml`, root `Cargo.toml`, 18 crates under `crates/`. Crate list: `docs/evidence/M0/workspace.txt`.
- Criterion 3 (checks): `deny.toml`. Output of fmt, clippy, nextest (69/69) and deny, all exit 0: `docs/evidence/M0/checks.txt`.
- Criterion 4 (CI): `.github/workflows/ci.yml` exists for both OSes; manual-only (D26), not run.
- Criterion 5 (window): tests `forge_dark_matches_design_md`, `no_hardcoded_colours_outside_theme`, `title_bar_is_40px_with_three_apps`, `logo_svg_loads` (`crates/forge-ui/tests/ui.rs`), `window_icon_png_decodes` (`crates/forge-app/src/main.rs`); screenshots `docs/screens/m0-windows.png`, `docs/screens/m0-windows-release.png`.
- Criterion 6 (logging): `file_log_lands_in_data_dir_logs`, `no_data_dir_means_no_files` (`crates/forge-app/src/logging.rs`); static checks in `docs/evidence/M0/local-first.md`.
- A1 (window on both OSes): Windows shown in `docs/screens/m0-windows*.png`; macOS deferred (D26).
- A2 (CI green): deferred (D26). Local checks are green instead: `docs/evidence/M0/checks.txt`.
- A3 (nothing outside `G:\Forge`): `docs/evidence/M0/c-watch-S1-S2-installs.txt` and `c-watch-S3pre-S3-app-runs.txt` are clean; `c-watch-S2-S3-build-period.txt` has 2 NEW entries, attributed in `local-first.md`. Final S3 → S4 diff (`c-watch-S3-S4-final-checks.txt`): 0 NEW, 0 REMOVED; the 1 CHANGED row is `%UserProfile%\.codex`, another app.
- Startup and memory are over budget on the dev PC (D24): `docs/evidence/M0/startup.txt`.

### M1 — Paths, storage, daemon
- `forge-paths`: data folder (asked on first run, stored in a tiny pointer file next to the exe), project `.forge/` layout, `ProcessFence`, `InstallMap`, C:/home watch.
- `forge-store` (`Store` trait + SQLite/rusqlite, migrations, WAL). `forge-core` types. `forge-daemon` with IPC (named pipe / Unix socket + token), event hub with replay, single instance.
- `forge doctor` (paths, IPC, store).
**Accept:** unit + integration tests for fence env, install map, C: watch (temp dirs), store migrations; UI ↔ daemon round-trip test; daemon survives UI restart.

**Evidence (done 2026-12-03 on Windows after one security review and fixes, D42; macOS code not compiled, D26):** `cargo nextest run -p forge-paths -p forge-core -p forge-daemon -p forge-app`: 184/184 pass; workspace clippy and fmt clean.
- Fence env: `fence_sets_every_var_inside_project`, `fence_keeps_toolchain_home_if_set`, `fence_for_data_uses_the_data_folder`, `fenced_child_sees_fenced_env` (`crates/forge-paths/tests/fence.rs`).
- No console window: `probe_direct_child_console_is_not_visible`, `fenced_grandchild_console_is_not_visible`, `no_source_uses_detached_process` (`crates/forge-paths/tests/no_console.rs`).
- Install map: `install_map_*` (8 tests, `crates/forge-paths/tests/install_map.rs`), incl. `install_map_corrupt_file_is_an_error_not_a_panic`.
- C: watch on temp dirs: `cwatch_*` (9 tests, `crates/forge-paths/tests/cwatch.rs`), incl. `cwatch_missing_root_is_ok`.
- Store migrations: `migrate_*` (`crates/forge-store/src/migrate.rs`); `open_sets_wal_fk_and_memory_temp`, `inspect_never_creates_or_migrates`, `schema_v1_tables_and_indexes` (`crates/forge-store/tests/sqlite.rs`).
- UI ↔ daemon round trip: `client_server_roundtrip_in_process` (`crates/forge-daemon/tests/server.rs`); `ping_spawns_daemon_and_round_trips` (`crates/forge-app/tests/daemon_cli.rs`).
- Daemon survives UI restart: `daemon_survives_spawner_exit` (`crates/forge-app/tests/daemon_cli.rs`).
- Doctor: `doctor_json_reports_paths_ipc_store` (`crates/forge-app/tests/daemon_cli.rs`); real output, daemon down (exit 1) and up (exit 0), in `docs/evidence/M1/doctor.txt`.
- Not yet proven: macOS paths and socket are compiled for but untested (CI is manual-only, D26).

### M2 — Engines
- Detect `claude`, `codex`, `cursor-agent`, `opencode` (+ versions) like TreeBoss; registry builds argv/env; NDJSON stream parsers per engine; resume; interrupt (process group / job object); idle + ceiling timeouts; usage/cost capture; plan-usage readers where the CLI exposes them.
- Optional API-key and Ollama backends behind the same trait (for cheap jobs).
**Accept:** recorded-stream fixtures per engine parse into identical event sequences (insta snapshots); a live smoke test (`--ignored`) runs a trivial prompt on each installed engine; interrupt leaves no orphan processes (test).

**Evidence (done 2026-12-03 on Windows; plan `docs/plans/M2-engines.md`, CLI notes `docs/plans/M2-engine-cli-notes.md`, decisions D43–D62; macOS code not compiled, D26):** `cargo nextest run -p forge-core -p forge-paths -p forge-engines`: 170 pass, 10 live tests ignored; workspace clippy and fmt clean.
- Fixtures → identical sequences: `claude_fixture_parses_snapshot`, `codex_fixture_parses_snapshot`, `opencode_fixture_parses_snapshot`, `cursor_agent_fixture_parses_snapshot` (insta, `crates/forge-engines/tests/snapshots/parsers__*.snap`) and `fixtures_parse_to_same_canonical_sequence` (`tests/parsers.rs`). Claude, codex and opencode fixtures are recorded from the real CLIs; cursor-agent is not installed, so its fixture is synthetic from the vendor docs.
- Live smoke: `live_smoke_{claude,codex,cursor_agent,opencode}` (`tests/live_smoke.rs`, ignored). Fresh turn + resumed turn pass on claude 2.1.280, codex 0.165.0 and opencode 2.2.5; cursor-agent skipped (not installed): `docs/evidence/M2/live-smoke.txt`.
- No orphans: `interrupt_leaves_no_orphan_processes`, `normal_exit_kills_leftover_grandchild`, `runner_drop_terminates_live_tree` (`tests/orphans.rs`, fake engine with child + grandchild); `terminate_tree_kills_grandchild`, `drop_kills_tree` (`crates/forge-paths/tests/process_tree.rs`).
- No visible console, real engines: `real_engine_tool_grandchild_has_no_visible_console_{claude,codex,opencode}` (`tests/real_engine_console.rs`, ignored): each engine's shell tool started a probe that reported `absent`: `docs/evidence/M2/real-engine-console.txt`. Fake-engine twin: `faked_engine_grandchild_console_is_not_visible`.
- Detection, registry, resume: `tests/detect.rs`, `tests/resolve.rs`, `tests/registry.rs` (incl. `no_engine_launch_uses_bypass_flags`, `argv_prompt_starting_with_dash_is_never_an_option`), `tests/cli_backend.rs` (`cli_backend_resume_passes_token_to_engine`).
- Timeouts: `idle_timeout_finishes_once`, `ceiling_timeout_finishes_once`, `interrupt_is_idempotent_and_finishes_once` (`tests/process_timeouts.rs`).
- Usage/cost and plan usage: `usage_is_cumulative_and_cost_is_exact`, `claude_rate_limit_event_becomes_plan_usage` (plan usage comes from claude's stream; no CLI has a headless reader, `unsupported_engine_has_no_plan_reader`).
- API-key and Ollama backends: `tests/api_backends.rs` against a local mock server (key redaction, loopback-only Ollama, no network at construction).
- Not done: the security-auditor pass was skipped by the user's decision (2026-12-03) and is deferred to one audit when the app is finished. macOS twins compile-untested (D26); on macOS the fence redirects `XDG_DATA_HOME`/`XDG_CONFIG_HOME`, which would hide opencode's sign-in (check before macOS work).

### M3 — Agentic mode UI (`design/canvases/Main.dc.html`)
- Sessions sidebar (current project only), transcript with grouped tool calls, plan cards, checkpoint + rewind, composer exactly as specified (status slot, chips, `+`, engine/pair chip, effort, agent, Build|Plan|Ask, context ring, Send/Stop), Ask mode (read-only, cheap model, cost footer).
- Virtualized transcript; markdown rendering; code blocks with highlighting.
**Accept:** visual match to the canvas reviewed by `ui-builder` + user screenshot sign-off; 10k-message transcript scrolls at 60 fps; Build/Plan/Ask enforced per engine (tests).

**Evidence (built 2026-12-03 on Windows; plan `docs/plans/M3-agentic.md`, decisions D63–D74, D111; ◐ until the user signs off the screens; macOS never compiled):**
- Slices on main: S1 contracts, store v2, mode policy (`6630c34`); S2 daemon turn service + git checkpoints (`b2e6dc8`); S4 transcript engine (`109b658`); S3 theme tokens, frameless merged title bar, 3-pane shell, `AgentPort` bridge (`e0fc33e`..`3fc9b7a`); S5 sessions, composer, popups, end-to-end wiring (`e3089de`); visual polish (`2e6a7e5`); review fixes for daemon, git and store (`798a70a`). UI review fixes (event replay dedup, kept drafts, kv off the UI thread, markdown parsed once per frame): merged (`549cc6c`).
- Tests: whole workspace `cargo nextest run --workspace` 383 passed, 14 skipped; `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` clean; release `target/release/forge.exe` built for the user to test. Full list: `docs/evidence/M3/tests.txt`.
- Interaction proof: `agentic_flow_with_fake_engine` runs open project → new session → Plan → Approve → Build → Rewind against a real in-process daemon with a fake engine.
- ☐ **Visual match to the canvas:** screenshots `docs/screens/m3-agentic-sample.png` (sample session) and `docs/screens/m3-empty.png` (empty state), taken through the hidden `--screenshot` path (D74; no window shown). User sign-off pending: the user will try the `.exe`. Exe evidence so far: in run 2 the real window matched the sample's arrangement (one 40 px bar, session rail, transcript and composer, Heads area; differences listed in `docs/evidence/M3/exe-test/run2/REPORT.md`), but the box stays ☐ until the user signs off.
- **Real-executable round 1** (release `forge.exe` at `aba47cf`, scratch project and data folder on G:, report `docs/evidence/M3/exe-test/REPORT.md`, D111): found 5 defects the headless tests had missed: rename froze the app (deadlock on egui's input lock), the transcript was empty after a restart (history never loaded on selection), an OS title bar showed above ours (frameless flag inverted), the engine picker was empty (the daemon's `Engines` reply was never stored), and a narrow window clipped content. All five fixed with tests (merge `8a6196d`). Build, Stop and rewind-after-edit could not be checked: claude hit the user's plan session limit. Nothing new appeared on C:; no console window appeared.
- **Real-executable round 2** (after the fixes, `docs/evidence/M3/exe-test/run2/REPORT.md`, screenshots `01-empty.png`..`06-restart.png` in the same folder): passed every step it could verify. One 40 px merged bar with maximise by double-click, minimise and close; engine picker lists Claude, Codex, OpenCode and Cursor as "Not installed", effort picker low..max; rename on Enter, filter and delete; Ask with the cost footer; Plan → Approve → codex Build with a checkpoint; Stop shows `Interrupted`; Rewind restores the files with branch and index untouched; project, session and transcript come back after a restart; the IDE layout opens. Not verified by automation: window drag, edge resize and the exact ~960×630 narrow size (covered by headless tests only). The report's headline says FAIL for step 5 because the file read `hellobye`; the Lead's reading is that the fixture file had no trailing newline and the content was the engine's own edit, not a Forge defect (the report keeps the failure on record).
- **Ask cost footer, measured (checkpoint, 2026-12-03):** the footer shows exactly the cost claude itself reports, not a unit bug. A 3-token haiku Ask cost `$0.1791` and a 533-token one `$0.1973` (earlier `$0.2036` for 475 tokens): the claude CLI bills about `$0.18` per Ask whatever its length, most likely its large system prompt being cache-written on each headless call. For a cheap Ask use an API-key backend or another engine; making Ask default to a non-CLI backend when a key exists is open for the user to decide. (The raw `total_cost_usd` is not stored, so exact equality was inferred from the stored microdollars `197279` and the three-point spread, not read from the CLI's field.)
- ☑ **10k messages at 60 fps:** `transcript_10k_lays_out_only_visible_blocks` (structural) and `transcript_10k_frame_budget` (release): p95 = 269.9 µs, p99 = 507.8 µs over 300 samples at 1440×900, against a 16.7 ms budget. This measures CPU layout and tessellation, not GPU raster. Command and numbers: `docs/evidence/M3/transcript-frames.txt`.
- ☑ **Build/Plan/Ask enforced per engine:** `plan_and_ask_never_resolve_to_build`, `launch_modes_match_d61_per_engine` (all four engines), `no_engine_launch_uses_bypass_flags`, and the daemon passes the mode through: `plan_turn_launches_read_only`, `ask_turn_launches_read_only`, `build_turn_launches_build`. Live `live_ask_cannot_write_{claude,codex,opencode}` are written but not run (they spend quota).
- Review: one independent pass, 12 findings (11 fixed or strengthened with tests; 1 open: Cursor Build `--force`): `docs/evidence/M3/review.txt`.
- Token and theme checks: `tokens_css_matches_theme`, `no_hardcoded_colours_outside_theme`.
- Not proven / open: macOS never compiled or run (traffic lights, frameless chrome). The Windows 11 snap-layout flyout over maximise is out of scope (D66). Cursor Build mode uses `--force`, which Cursor documents as "allow commands unless denied"; unverified (CLI not installed) and needs the user's decision. The Heads' worktrees are created by the user's treeboss tool under `C:\Users\andu0\.treeboss\worktrees` (source copies only; build output stays in `G:\Forge\target`); flagged to the user.

### M4 — Hydra
- Pairs + recipes, roles library, MCP `subagent_*` tools via `forge mcp-serve`, per-head worktrees, merge as uncommitted changes, Heads panel live windows (thinking + tools stream, Interrupt/Message/Diff/Open).
**Accept:** end-to-end test with a fake engine: lead spawns 2 heads, both edit, merge lands both diffs; interrupting a head pauses it and the lead receives a notice; no head can write outside its worktree (test).

**Evidence (built 2026-12-03 on Windows; plan `docs/plans/M4-hydra.md`, decisions D75–D85, D110; ◐ until the user signs off the Heads screens and a real-engine Hydra run has been done; macOS never compiled):**
- Slices on main: S1 contracts, store v3, head fence, MCP attach (`f24eae2`); S2 git worktrees, merge from merge-base, escape audit (`a139d30`); S3 `HeadService` and daemon wiring (`9b837bf`, live stats `a6052e1`); S4 `forge mcp-serve` with `subagent_*` tools (`b1e6d59`); S5 live Heads panel, pair chip, head diff view (`0968545`, `a5c453b`, `df5f17c`, merge `43a9640`); S6 acceptance tests and the nested-reply fix (`6554bfa`, `703311d`, merge `b9aa2f6`).
- Tests: whole workspace at `e1e3710` (after the review fixes), `cargo nextest run --workspace` 600 passed, 16 skipped (573 passed at `9da7817`, before them); `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` clean, all in an isolated target folder (D109). Key tests: `docs/evidence/M4/tests.txt`.
- ☑ **Lead spawns 2 heads, both edit, merge lands both diffs:** `lead_spawns_two_heads_both_edit_and_merge_lands_both_diffs` (`crates/forge-app/tests/hydra_e2e.rs`): real daemon, real `forge.exe mcp-serve` child over stdio, fake engines. Unit twins: `merge_lands_two_heads_uncommitted`, `repeat_merge_applies_only_new_commits`, `merge_works_after_head_merged_main`.
- ☑ **Interrupting a head pauses it and the lead gets a notice:** `interrupting_a_head_pauses_it_and_lead_gets_notice` (same file); `next_lead_prompt_carries_head_notices`.
- ☑ **No head can write outside its worktree, as far as the tests can prove:** `head_cannot_write_outside_its_worktree`, `audit_reports_write_outside_worktree`, `escape_is_reported_and_fails_head`. On Windows a write outside the worktree is **detected** (tree hash of sibling worktrees, `.git/hooks` and `.git/config` fingerprint; the head is marked `Escaped` and its merge refused), **not prevented** by the OS: codex `workspace-write` confines its shell, claude's and opencode's shell tools are not OS-confined (D82). Goes to the final audit.
- The acceptance tests found one real bug: `Reply` and `HeadReply` both used the internal `r` serde tag, so a `Reply::Heads(HeadReply)` wrote a duplicate tag and clients dropped the connection. Fixed, protocol 5 (D110).
- UI: live Heads panel (thinking and tools stream, Interrupt, Message, Diff, Open), pair chip, head diff view; headless tests in `crates/forge-ui/tests/heads.rs`; screenshot `docs/screens/m4-heads-sample.png` (sample data, hidden `--screenshot` path).
- Product answers applied (D83, D81, D85): read-only heads run in the lead checkout; the lead is never woken automatically (notices prefix its next prompt); pair ×N is a hard cap; recipes use each engine's default model (this PC's codex had no `gpt-5.5`).
- Review: one independent pass over M4–M6 found 14 defects, all fixed with tests that failed before (merge `e1e3710`); one-line list with fixing commits in `docs/evidence/M6/review.txt`. M4 items: head create not transactional, slug collision across leads, closed-head branch tip lost, escape audit gaps.
- **Real-executable checkpoint (2026-12-03, release `forge.exe`, reports `docs/evidence/M6/exe-test/REPORT.md` run 1 and `run2/REPORT.md`; summary `docs/evidence/M6/checkpoint.txt`):** run 1 could not create heads. Two root causes, both fixed with tests that failed before: the "Opus leads Codex ×2" lead actually ran on codex because the pair recipe's lead engine was never applied (`43e2363`: pair sessions now lead with the recipe's lead engine and are refused if it is not installed), and codex needed per-tool MCP approval, so head creation was rejected (`848f644`: scoped Forge tools are pre-approved per engine — codex `mcp_servers.forge.tools.<tool>.approval_mode="approve"`, opencode scoped `permissions`, claude's scoped `--allowedTools` pinned by test; only scoped tools, never a blanket approve). Run 2 on the real exe: a real Claude-led pair (`Opus leads Codex ×2`) spawned two codex heads with live cards (`Now:` activity, +/− counts), worktrees under `proj/.forge/worktrees`, interrupt of one head and resume by Message, and the lead merged `src/lib.rs` as uncommitted changes with branch and HEAD untouched; both head worktrees were cleaned up. Screens `docs/evidence/M6/exe-test/run2/03-hydra-live.png`, `04-hydra-merged.png`.
- Partial: the head **Diff** button showed nothing when clicked after both heads had closed (observed once, not confirmed for active heads); a fix is in progress and is not claimed here.
- Not proven: opencode as lead or head in a real run, and opencode's `OPENCODE_CONFIG_CONTENT` MCP attach (its scoped `permissions` are only unit-tested); Cursor cannot lead a pair; macOS never compiled; the user's own sign-off of the Heads screens.

### M5 — IDE mode (`IDE.dc.html`)
- Explorer with git badges, editor (tree-sitter highlighting, change gutter incl. "agent changed" marks, find/replace, conflict-safe save), terminal (portable-pty + VT parser, scrollback survives UI restart), source control panel (stage/unstage/commit/branches), Agent | Heads right panel.
**Accept:** open a 50k-line file smoothly; terminal runs `cargo build` with colours; staging hunks works (tests on a fixture repo).

**Evidence (built 2026-12-03 on Windows; plan `docs/plans/M5-ide.md`, decisions D86–D98; ◐ until the user signs off the IDE screens; macOS never compiled):**
- Slices on main: S1 IDE shell and Explorer (`5c64d2a`); S2 repo backend and IPC (`a072b4a`); S3 daemon terminals, `portable-pty` and `alacritty_terminal` (`d37e36e`, `1959244`, `8ef5399`, merge `064aa5b`); S4 editor (`e911e7b`, `1f0aa32`); S5 terminal view and dev-server button (`def7584`); S6 source control UI and agent/user gutter marks (`95e9ebb`, base fix `0e75958`, layout polish `47108f9`). The protocol went to 4 for the repo and terminal families (D110).
- Tests: workspace at `e1e3710` as in M4 (600 passed, 16 skipped; clippy and fmt clean). Key tests and numbers: `docs/evidence/M5/tests.txt`, `docs/evidence/M5/editor-frames.txt`.
- ☑ **50k-line file opens smoothly:** `open_50k_lines_lays_out_only_visible` (structural: at most 70 lines laid out per frame) and `editor_50k_frame_budget` (release, headless, ignored, scrolling, 240 samples): **p99 = 0.155 ms** of CPU layout and tessellation against a 16 ms assert (D96 target p95 < 4 ms). This is not GPU raster time.
- ☑ **Terminal runs `cargo build` with colours:** the first real-exe run (2026-12-03) showed plain, uncoloured `cargo build` output: the launcher's inherited `NO_COLOR`/colour policy reached the PTY shell. Fixed in `66fff1e` (the colour policy is stripped from terminal PTYs; `forge-paths` `os.rs`/`fence.rs`, D-note in `docs/DECISIONS.md`). Proof: the real-PTY test `cargo_build_output_has_colours` (`crates/forge-daemon/tests/terminals.rs`; it re-runs itself with `NO_COLOR=1` inherited, runs `cargo build --offline` on a fixture crate through the daemon's PTY and asserts that the `Compiling`/`Finished` text is green in the terminal model fed with the real PTY bytes; it is the test that failed before the fix), plus the re-run on the real exe: `cargo build --offline` printed `Compiling` and `Finished` in green, `where.exe cargo` and `$env:CARGO_HOME` showed Forge's toolchain paths (`docs/evidence/M6/exe-test/run2/01-terminal-build.png`). Pieces also proven: `ansi_colours_parse_into_cells` (`forge-term`), `terminal_view_renders_colours_from_grid`, `echo_roundtrip_through_pty`, `scrollback_survives_ui_reconnect`, `close_kills_process_tree`, `pty_spawns_shell_without_console_window`, the `ESC[6n` reply (ConPTY waits for it), `idle_shell_does_not_block_daemon_idle_exit`, `running_command_holds_busy_counter`.
- ☑ **Editor fixes found by the real exe (run 1, fixed in `dc5a0d6`, each with a test that failed before; re-run PASS):** Ctrl+S did nothing (the handler lived only in the editor widget's render path; now handled at IDE level); an open file changed on disk was never noticed (open files were not watched; now a disk watcher refreshes a clean buffer in about 1.5 s and shows the conflict bar over a dirty one, and Ctrl+S never overwrites the disk version silently; Reload restores it); agent/user gutter marks never appeared (no repaint after the debounced diff finished). Re-run: Codex Build edit showed a green mark, a manual edit an amber one (`docs/evidence/M6/exe-test/run2/02-gutter-terminal.png`).
- ☑ **Staging hunks works on a fixture repo:** `staging_hunks_works_on_fixture_repo` (`crates/forge-git/tests/repo.rs`), with `stage_single_hunk`, `unstage_single_hunk`, `discard_takes_safety_snapshot`, `branch_create_and_switch_refuses_dirty`.
- Also built: Explorer with gitignore dimming and porcelain-v2 badges (polling, no `notify`, D93), CRLF/BOM-preserving conflict-safe save (`save_detects_external_change`, `save_preserves_crlf`), find/replace, tree-sitter highlighting, gutter marks (green = agent since the last turn boundary, amber = your edits, red notch = deletion; `gutter_marks_agent_vs_user_vs_deleted`), dev-server button as a Forge-managed PTY (D95), IDE tokens (D97), Explorer delete to `.forge/trash` (D98).
- Screenshots (sample data, hidden `--screenshot` path): `docs/screens/m5-ide-sample.png`, `docs/screens/m5-scm-sample.png`. The M3 exe round 2 also opened the IDE layout in the real window (Explorer, empty editor, bottom tabs, Agent transcript at right); that was a layout check only.
- Review: one independent pass over M4–M6 found 14 defects, all fixed with tests that failed before (merge `e1e3710`); one-line list with fixing commits in `docs/evidence/M6/review.txt`. M5 items: PTY job adoption race (D112), blocking terminal IPC, bracketed-paste injection, discard glob and symlink handling, hunk patches vs user diff config, mixed line endings, save fidelity, find re-scan.
- Real-exe checkpoint (run 1 FAIL with 5 defects, run 2 PASS+NOTES): the editor, terminal and source control were driven in the real window by a test agent (stage hunk and commit passed in both runs; branch picker listed `master`; `Run dev` ran `cargo run`). A person has not yet looked at them.
- Not proven: terminal frame budget (< 3 ms at 200×50) and idle CPU are targets with no measuring test; the user's own sign-off of the IDE screens; a persistent dev server's Stop dev (the fixture exits at once); macOS (`$SHELL`, openpty) never compiled.

### M6 — Code index + benchmark harness
- `Index` trait; CodeGraph backend: install on request into the chosen folder, auto-index repos without an index (one at a time, `.codegraph/` added to `.gitignore`), auto-sync on file changes (debounced), telemetry off. Agents get `codegraph_explore`.
- `forge-bench` harness per `docs/BENCHMARK.md` (runs headless engines on task sets, records tokens/tool calls/time/cost/correctness).
**Accept:** index stays synced after edits (test); bench runs the "none vs CodeGraph" baseline on two repos and writes a report.

**Evidence (built 2026-12-03 on Windows; plan `docs/plans/M6-index.md`, decisions D99–D108; ◐ until the user installs CodeGraph and the real-backend items below are checked; macOS never compiled; nothing was downloaded):**
- Slices on main: S1 contracts, backends and the pinned installer (`82a6d96`, `13f5e49`, merge `f1f9665`, protocol 6); S2 indexing service and daemon wiring (`eebc555`); S3 `codegraph_explore` over Forge MCP, `McpCap` scopes, `forge index` CLI (`2bf079b`, `89515b0`, `90df8d3`, merge `4cb7cfe`); S4 `forge-bench` (`a50e7f2`, merge `18ee506`); S5 index chip, install dialog and acceptance (`ef9c8b2`).
- Tests: workspace at `e1e3710` as in M4 (600 passed, 16 skipped; clippy and fmt clean). Key tests: `docs/evidence/M6/tests.txt`.
- ☑ **Index stays synced after edits:** `index_stays_synced_after_edit` (`crates/forge-index/src/service.rs`), `sync_after_turn_end`, `debounce_settles_after_quiet_and_caps_at_30s`, `fingerprint_changes_when_a_file_changes`; end to end `index_e2e_install_index_edit_explore` (`crates/forge-app/tests/index_e2e.rs`): install from a loopback fake release server, index with a scripted fake `codegraph` binary, edit, sync, explore the new symbol, all through the daemon. The service tests use `FakeIndex`; **real CodeGraph CLI behaviour is unverified** until the user installs it (plan flags V1–V6: its argv, output and exit codes were taken from its docs).
- ☑ **Bench harness runs the baseline on two repos and writes a report:** `bench_none_vs_codegraph_on_two_repos_writes_report` (`crates/forge-bench/tests/bench.rs`): 13 task slots × 2 arms × 3 runs (12 tasks measured per arm, 1 skipped), Markdown and JSON written. ☐ **Real "none vs CodeGraph" numbers:** not produced. The test uses the fake engine and a fake index, so the report is headed `SYNTHETIC (fake engine, proves the harness, not CodeGraph)`. A real run needs CodeGraph installed and `--yes` for a real engine (D104).
- Installer proof (all against a local server; no network call is made by any test or build): `install_from_local_server_verifies_sha256`, `install_refuses_bad_checksum`, `install_refuses_c_drive_without_confirm`, `extract_is_zip_slip_safe`, `no_network_before_install_call`, `pins_have_exact_hashes_and_sizes` (pinned v1.6.7, sha256 and size in source; SLSA attestation not verified, D101).
- Local-first: telemetry forced off on every CodeGraph call and only an allow-list of subcommands is run (D107); `.codegraph/` goes into the repo's `.gitignore` (D108); agents cannot install over MCP (D101, D100).
- UI: index chip and install dialog; `crates/forge-ui/tests/index.rs`; screenshot `docs/screens/m6-index.png` (sample data).
- Review: one independent pass over M4–M6 found 14 defects, all fixed with tests that failed before (merge `e1e3710`); one-line list with fixing commits in `docs/evidence/M6/review.txt`. M6 items: installer source override honoured in release builds, non-atomic `.gitignore` write that ignored negations.
- Real-exe checkpoint (both runs): the index chip and install dialog were seen in the real window (CodeGraph 1.6.7, MIT, 54 MB, destination in the data folder; popup says "CodeGraph is not installed" and offers install). Nothing was installed and nothing was downloaded (`data\tools` empty). Run 1 opened the native folder picker and cancelled; the C: warning state was never reached.
- Not proven: CodeGraph itself (never downloaded or installed here, so no real index has been built), a real-engine bench run, the token/time savings claim (that is the benchmark's job), the C: warning in the real dialog, macOS.

### M7 — Agent browser (`Browser.dc.html`)
- Chrome for Testing fetched only on request (to the chosen folder); CDP via `chromey`; screencast into an egui texture; Take over (input forwarding); Pause/Stop; device presets; one tab per agent + My tabs; steps log; steer box; console/network panels; Vault sign-ins injected without exposing values.
**Accept:** < 100 ms input latency locally; switching presets < 100 ms; agent steps recorded; tests against a local fixture site.

**Evidence (built 2026-12-03 on Windows; plan `docs/plans/M7-browser.md`, decisions D114–D128; ◐ until the user signs off the Browser screen and the post-M7 real-exe checkpoint is done; macOS never compiled; evidence `docs/evidence/M7/`):**
- Slices on main: S1 domain, `forge-install` extraction, pins and launch (`b1b7166`, protocol 7); S2 `BrowserService` over a `CdpLink` seam with `FakeCdp` and our own `tokio-tungstenite` client (`0bb3edb`, D124); S3 daemon `browser_wire.rs`, IPC `Request::Browser` / `Reply::Browser` / ephemeral `ServerMsg::Browser`, 12 browser MCP tools from `McpScope{heads, browser}`, `forge browser status|install` CLI (merge `30ee181`, protocol 8); S4 Browser view in `forge-ui/src/browser/**` with its own `BrowserPort` and `forge-app/src/browser_link.rs`, user `Navigate`/`SetDevice` (merge `9f77f19`, protocol 9, `3978822` canvas layout); S5 acceptance test, real `chrome.exe` run and the `BrowserInput::Text` serialization fix (`6bbf04a`, `caf71f2`, `b025eb6`); independent review fixes (merge `1d58313`).
- Tests (affected crates only; no whole-workspace run was recorded for M7): review round `cargo nextest run -p forge-core -p forge-browser -p forge-daemon -p forge-mcp -p forge-app` 286 passed, 2 failed, 5 skipped at the slice, the 2 being stale protocol-8 IPC snapshots fixed in `30ef86b` (`forge-core` then 40/40); fmt and workspace clippy `-D warnings` clean (`docs/evidence/M7/review.txt`).
- ☑ **Agent steps recorded:** `browser_steps_replay_to_late_client` and `frames_never_reach_the_hub_store` (`crates/forge-daemon/tests/browser.rs`: durable `browser.step` events replay to a late client, frames never reach the store), `step_log_is_bounded_and_keeps_order` (`forge-browser/src/steps.rs`), and `browser_e2e_install_open_drive_takeover_stop` (`crates/forge-app/tests/browser_e2e.rs`), which asserts a durable `browser.step` for each tool and a failed step for the call refused after Stop.
- ☑ **Tests against a local fixture site:** `crates/forge-browser/tests/fixture-site/**` served over loopback in `fixture_site_is_served_and_used_for_navigation` (`tests/service.rs`, `FakeCdp` transcript; click by snapshot ref is `click_by_snapshot_ref`); `browser_e2e_navigate_click_assert_over_mcp` (`crates/forge-app/tests/hydra_e2e.rs`, real daemon + `mcp-serve` child); and the real-Chrome run below.
- ☑ **Chrome for Testing fetched only on request, into the chosen folder, recorded in `InstallMap`:** `install_system_drive_needs_confirm`, `no_network_before_install_call` (`crates/forge-install/tests/install.rs`), `pinned_targets_all_have_sha256_and_size` (`pins.rs`), `cli_browser_install_has_no_default_dest` (`forge-app/src/cli.rs`), and the e2e install against a loopback server. Real pins for win64, mac-arm64 and mac-x64 (one-time user-approved download, `docs/evidence/M7/pins.txt`). Real install on this PC PASS in 3.38 s (`live_installs_pinned_win64_archive`, `docs/evidence/M7/live-chrome.txt`; not re-run in S5 because its archive was deleted on purpose, `live.txt`).
- ☑ **Real Chrome, headless:** `live_chrome_headless_profile_cdp_frame_and_no_window` PASS twice (1.738 s and 1.074 s whole sequence): no console, 0 visible main windows, profile inside the project, navigate + JPEG screencast frame acked + evaluate OK, 0 Chrome processes left. C: watch: 0 Chrome-attributable rows (`live-chrome.txt`, `live.txt`); a first run touched `%LocalAppData%\Packages\cr.sb.net…`, fixed by disabling `NetworkServiceSandbox` (D115, audit item).
- ☑ **Agents get the tools; modes enforced:** `tools_list_full_vs_readonly_access`, `not_installed_error_guides_install` (`crates/forge-mcp/tests/mcp.rs`), `agent_session_comes_from_cap_not_params` (`crates/forge-daemon/tests/browser.rs`), `mcp_serve_browser_never_opens_a_console` (`crates/forge-app/tests/mcp_serve.rs`); Build/heads = Full, Plan/Ask = ReadOnly, `allowedTools` from `scope.engine_tool_names()` (D120).
- ☑ **Control and policy:** `control_transition_table` (`forge-core`), `stop_revokes_browser_but_not_turn`, `take_over_forwards_input_and_pauses_agent`, `steer_note_delivered_with_next_result`, `url_policy_table`, `download_dialog_and_file_chooser_are_denied`, `signin_secrets_are_redacted`, `shutdown_kills_chrome_tree`, `launch_spawns_without_console_window`.
- ☑ **Switching presets < 100 ms, fake side only:** `device_preset_switch_applies_metrics` (`tests/service.rs`) asserts the whole switch against `FakeCdp` takes under 100 ms; `device_presets_match_plan` (`forge-core`). ☐ **Not measured on real Chrome** (the first re-rendered frame after a preset switch): `docs/evidence/M7/latency.txt` says NOT MEASURED; no probe exists.
- ☐ **< 100 ms input latency locally:** **not measured.** Input forwarding is proven functionally (`take_over_forwards_input_and_pauses_agent`, `page_input_reaches_the_port_after_takeover`, `input_not_forwarded_unless_taken_over`, `mouse_move_coalesced_to_latest`, `map_to_page_roundtrip_per_preset`) and the screencast loop works on real Chrome, but there is no input-event-to-frame timing on real Chrome (`latency.txt`). Left unchecked until a probe measures it.
- ☐ **Vault sign-ins injected without exposing values:** seam only (D122: `SignIns`, `NoSignIns`, redaction tests); the Vault does not exist yet, so nothing is injected.
- ☑ **Browser view built to `Browser.dc.html`** (tests in `crates/forge-ui/tests/browser.rs`, e.g. `control_buttons_for_every_control`, `steer_box_states`, `tab_segment_counts`, `latest_frame_replaces_older_and_repaints_once`, `phase_to_install_state_table`, `sample_browser_renders_canvas_copy_headlessly`; `no_hardcoded_colours_outside_theme` still green). Screenshot, sample data (`FakeBrowserPort`): `docs/screens/m7-browser.png`. ☐ **Visual match with the canvas:** awaiting the user's sign-off, and the items the canvas does not show (not-installed empty state and install dialog, device preset switcher, paused/driving/stopped/crashed banners, My tabs view, Network pane, steer read state, blocked-URL notice, "Saved sign-ins: none yet") need that same sign-off.
- Also built: durable URL strip (query and fragment never stored, review finding 7), steer survives screenshot/assert replies, Back availability from navigation history, bounded pending network rows, screenshot reply with image block and path (base64 at the wire).
- Review (one independent pass, 12 findings; `docs/evidence/M7/review.txt`): 11 fixed with tests that failed first (1 steer consumed by screenshot/assert, 2 screencast start failure leaked a subscriber, 3 steer read state lost on a dropped push, 4 failed network requests never completed and pending rows unbounded, 5 publish high-water mark not reset after reinstall, 7 URL secrets in durable rows, 8 screenshot png serialized as a number array, 9 a full input queue could drop a key-up and a queue error was silent: `full_input_queue_never_drops_key_up`, `input_queue_error_becomes_a_visible_banner`; 10 link reconnect loops spun without backoff: `durable_worker_backs_off_when_daemon_is_down`, capped backoff 250 ms to 3 s on all link reconnect loops and the durable worker subscribes only to the open project's topic; 11 Back availability; 12 closed or vanished tabs kept stale subscriptions: `closed_tab_leaves_desired_set`, `vanished_selected_tab_unsubscribes_stale_subscription`); 6 (`control()` has no project check) is deferred to the final security audit (D128).
- Gaps: the per-project persisted `browser.tools` setting is not built (only runtime `BrowserAdmin::SetEnabled`); the Elements and Recording panes are placeholders (recording was cut first, as planned); popup folding, JS dialogs and file choosers were never exercised on real Chrome (only `FakeCdp`); R3 (idle frame flicker), R4 (Chrome background traffic) and `DevToolsActivePort` split timing were not recorded separately; the post-M7 real-exe checkpoint has not run.
- Not proven: macOS (`.app` symlink extraction, exec bits, `mock-keychain`), a real agent driving a real page through a real engine, the user's own sign-off.

### M7.5 — Stabilize what exists (plan `docs/plans/M7.5-stabilize.md`, D131)
- No new features: finish and fix what is on screen. S0 measure in the real exe; S1 instant project open; S2 a real terminal; S3 every failure visible (banner, log line, timeout + Retry), browser reopen and `+`; S4 agent picker v2 with real model names and IDs (canvas first); S5 Ctrl+K command palette (canvas first); S6 source control at IDE level (canvas first); S7 lightness pass; S8 dead-control sweep; S9 canvas match; S10 user acceptance.
- Agents first (D155–D161, plan `docs/plans/agent-native.md`): slices AN0–AN5 go before S5 — catalogue and entry tools, `forge_ui_*`, existing features in the catalogue, session ledger / hand-off / compact and the project settings store, benchmark baseline.
  - AN0 (2026-12-04, WebView2 browser, protocol 14): on main; browser fixes listed in `docs/HANDOFF.md`, D133, D153, D162, D163.
  - AN1 (2026-12-05, D164–D166): `scripted_agent_lists_catalogue_reads_sessions_and_creates_one` (forge-app), `read_sessions_lists_the_same_rows_as_list_sessions`, `act_session_create_reaches_the_typed_handler` (forge-daemon), `catalogue_ids_unique_and_well_formed`, `exposure_names_only_catalogue_ids` (forge-core), `tools_list_fits_the_token_budget_for_every_turn_kind` (forge-mcp; largest row about 2944 of 3000). Catalogue holds three entries until AN3.
  - AN2 (2026-12-05, D167–D169): headless `agent_lists_every_disabled_control_on_the_agentic_screen`, `my_tabs_click_is_reproduced_or_explained`, `people_only_controls_refuse_agent_clicks` (forge-ui `drive_acceptance`); `interactive_controls_without_agent_id_never_grow_per_screen` (ratchet); `scripted_agent_snapshots_and_clicks_a_headless_window_over_mcp` (forge-app, needs `dev-ui-drive`). Full check on the touched crates: 828 passed, 15 skipped. **Open (not ticked):** the owner's real-exe `forge_ui_*` check; the "agent is driving" banner (canvas first); IDE mode has no session switcher (canvas first); popups anchored to named buttons are missing from snapshots; some protected controls are untested because sample screens cannot reach them; the dev env var applies to every project (D160); WebView2 makes a new environment per tab (unmeasured).
**Accept:** every budget in the plan met in the release exe (open project < 150 ms, keystroke echo < 30 ms, frame p95 < 8 ms, idle CPU ~0%); every visible control works or says why not; the user signs off each area in the real exe.

### M8 — Settings, themes, MCP manager, Planner
- Settings pages per `docs/PRODUCT.md` §11. Zed theme JSON + icon-theme import (search the Zed store on request), installed list with live preview (`SettingsAppearance.dc.html`). MCP: install-from-list + manual JSON + Test. Skills and agent roles editors. Planner board (`Planner.dc.html`).
**Accept:** import 3 real Zed themes and apply live; add an MCP server both ways and see it offered to the next turn.

### M8.5 — Plugins (D147; plan `docs/plans/M8.5-plugins.md`; reference `docs/research/kirocrew.md`)
- One manifest per plugin (name, version, the Forge seam level it needs, optional signature, permissions, platform) declaring what it adds: agent tools, MCP servers, skills, agents, scheduled jobs, commands, panels and actions. Every plugin runs out of process through the process fence (hidden console, job object) and talks to Forge over MCP plus a small Forge protocol. Permissions are granted by the user; an update that asks for more waits for approval while the rest keeps working. UI is declarative (panels, tables, metrics, actions drawn by Forge in egui); rich pages go in the sandboxed web view. Third-party plugins are off by default; nothing is installed, downloaded or allowed on the network until the user chooses it. Settings page for plugins (canvas first).
**Accept:** a sample plugin written outside Forge adds a tool, a panel and a command; a revoked or crashed plugin never affects Forge or another plugin (tests); an update that adds a permission stays held until approved (test).

### M9 — Artifacts (`Artifacts.dc.html`)
- Canvas format (index JSON + HTML artboards), `wry` host with pan/zoom/artboards/layers/comments/play, MCP tools (`canvas_tree`, `canvas_patch`, `canvas_insert_blocks`, `canvas_guide`), live reload per artboard, export (HTML/PNG/PDF), hand-off to IDE, token cost per edit.
**Accept:** an agent changes a headline on two artboards with < 2k tokens (measured); hand edits and agent edits never clobber each other (test).

### M10 — Evidence + REA (`Evidence.dc.html`)
- Investigations/captures/notes/findings, auto kind detection, runs as sessions, REA MCP (pinned `rea-agents`), readiness checks with install help (user-chosen location), Build selected brief.
**Accept:** capture a fixture site; save an REA result for a sample binary when REA is ready; findings status flow tested.

### M11 — SEO app (`SEO.dc.html`)
- Built on M8.5: a core (SEO screens, sites list, results store, reports, fixes as branches, a basic crawler and audit so it works with no plugins) plus plugins per source (PageSpeed, Search Console, GA4, rank tracking, others). Sites (link to project), crawler + audit checks, PageSpeed, keyword rank tracking, reports; optional Search Console/GA4 via the user's own OAuth client; fixes as branches in the linked repo.
**Accept:** full audit of a local fixture site with correct findings; no network call without a configured source.

### M12 — Automations (`Automations.dc.html`)
- Workflow YAML schema + validator, runner, triggers (manual, schedule, git, SEO events, local webhook), step executors (script, agent, gate, git, deploy via SSH/command, browser smoke test, SEO), declared permissions, runs history, "describe a workflow" → agent drafts YAML.
**Accept:** the Release-to-production example runs end to end against a local fake server with rollback on a failing smoke test.

### M13 — Remote access + phone UI (`SettingsRemote.dc.html`, `Phone.dc.html`)
- Off/LAN/Tailscale, bound to one interface only, host allow-list, QR pairing (one-time, short-lived, rate-limited), device tokens (hashed, expiring, revocable), default-deny route policy, phone web UI.
**Accept:** `security-auditor` sign-off; tests for every denied route; pairing rate limits.

### M14 — Packaging, updates, doctor
- Velopack: Windows Setup with `--installto` and MSI with folder picker; macOS `.app` + `.dmg` (unsigned OK). Update check only when enabled. `forge doctor` full report. Crash handler writing a report to the data folder.
**Accept:** fresh install on a clean Windows VM writes nothing to C: beyond the documented exceptions (listing diff attached).

### M15 — Emulators
- Android: emulator over gRPC inside a panel, scrcpy for devices, SDK/AVD in the chosen folder. iOS (macOS only): simctl + idb panel.
**Accept:** boot an AVD, stream it at ≥ 30 fps, tap/type works; iOS on the macOS CI runner smoke test.

### M16 — 3D LOD index
- See `docs/INDEX-3D.md`. Prototype as `index3d` backend, then the full benchmark (`docs/BENCHMARK.md`).
**Accept:** report comparing none / CodeGraph / 3D; switch the default only if 3D wins on tokens and time with correctness ≥ CodeGraph.

## Proposed

- [ ] M3 — Agentic mode UI {#r1} (spec: specs/001-m3-agentic-mode-ui) (docs: docs/plans/M3-agentic.md)
  Engine side (S1 contracts/store/modes, S2 daemon turns + checkpoints) on main; screen slices S3–S6 pending the user's approval of the plan's §6 states.
- [ ] M7 — Agent browser {#r2} (docs: docs/plans/M7-browser.md)
  S1 (domain, forge-install, launch, CDP seam) and Chrome for Testing 158 pins with live proof are on main; S2 BrowserService and the data-folder default are in flight; S3–S5 per the plan.
- [ ] M7 S3–S4: browser wiring and Browser view {#r3} (spec: specs/002-m7-agent-browser-wiring-view) (docs: docs/ROADMAP.md)
  Daemon/IPC/MCP/CLI wiring for the BrowserService and the egui Browser view to Browser.dc.html.
