# Forge — handoff prompt for the next Lead session

Paste everything below the line into a new Claude Code session opened in `G:\Forge`.

---

You are the **Lead** for Forge (see `CLAUDE.md`). Continue from where the last Lead stopped.

## Current state (2026-12-05). Read this first; the sections below it are history

**Update 2026-12-05 (`main` at `5cde861`, protocol 17, decisions up to D169):** AN0 (WebView2 browser), AN1 (catalogue and five entry tools) and AN2 (`forge_ui_*`, dev builds only, D168) are on main; the "Commits" and "Open" lists below predate this and the browser work they describe is committed. **Next, in order:** AN3 existing features into the catalogue; AN4 session ledger, hand-off, compact and the project settings store; AN5 benchmark. **Open:** the owner's real-exe `forge_ui_*` check; the "agent is driving" banner and an IDE-mode session switcher (canvas first); the dev env var is not per project (D160). **Subagents:** run `. scripts/forge-env.sh` with their own `CARGO_TARGET_DIR` (`target\wt-<id>`), and fast-forward the worktree to `main` before starting.

**Goal (D155, `docs/PRODUCT.md` §0):** Forge is built for AI agents first. Every feature has an agent surface as complete as its screen (readable state with stable IDs, typed tools, patches, cheap checking, discovery), and "done" includes a test that an agent drives it through tools alone. A Rust 3D engine for agents follows later as its own project. The planning brief is `docs/plans/agent-native-brief.md`; its plan goes to `docs/plans/agent-native.md`. If that plan exists, it overrides the order below.

**Commits:** `main` at `8df3d00`, nothing pushed. **Uncommitted, all tested on the touched crates (fmt, clippy on those crates, comment ratchet green); commit only when the owner says so:**
- WebView2 browser, slices 1–5 (D133, D153, protocol 14). Chrome for Testing is removed. New: `forge-app/src/webviews.rs`, `forge-browser/src/{attach,views}.rs`, `forge-ui/src/browser/{banner,native}.rs`, back/forward/reload icons, `THIRD-PARTY-NOTICES.md`.
- Fixes found in the real exe on 2026-12-04, each with a test that failed before:

  | Fix | Code | Test |
  |---|---|---|
  | Desktop preset sets no emulation, so the page fills the pane | `actions.rs` | `desktop_preset_lets_the_page_fill_the_pane` |
  | A typed address without a scheme opens | `toolbar.rs` `typed_address` | `a_typed_address_without_a_scheme_still_opens` |
  | Back is re-read on page load | `service.rs` `history_has_back` | `back_turns_on_once_the_page_loads_even_if_history_lagged_the_navigation` |
  | Hiding a view returns the keyboard to Forge | `webviews.rs` | `hiding_the_page_gives_the_keyboard_back_to_forge` |
  | Control changes are pushed to the pane | `service.rs` `control` | `take_over_is_announced_to_the_pane` |
  | Session saves are sent in order (D154; a Devin session came back as Claude after restart) | `agent_link.rs` `spawn_session_writer` | `quick_session_saves_land_in_the_order_they_were_made` |

- Docs: D153 (updated), D154, D155, PRODUCT §0, ARCHITECTURE and LOCAL-FIRST for WebView2, the build order in `docs/plans/M7.5-stabilize.md` ("Build Forge in Forge"), `docs/research/kirocrew.md`, the brief.

**Seen working in the release exe (2026-12-04):**
- Page fills the pane; typed `example.com` opens.
- Reload; Back right after a link click.
- Typing reaches the composer after the browser pane closes.
- Claude drove the agent browser over MCP (`browser_navigate` + `browser_snapshot`, answered "Example Domain").
- The agent banner (LIVE, Pause, Take over, Stop) shows above a full-size page.
- Picking Devin, then Claude, saves to the store.

**Open, in this order:**
1. **"My tabs" in the title bar ignores clicks in the real window.** The headless test `my_tabs_segment_switches_on_click` (crates/forge-ui/tests/browser.rs) passes, and nothing in the code resets the segment. Next step: add a `tracing` line at the segment click and at `shell.rs` where `pane.segment` is set, then check once in the exe. Don't guess. `+` still reaches the user's tabs.
2. **Take over** is fixed with a test but not yet seen in the exe.
3. **Pop-ups** opening in the same tab, and **session delete removing `.forge\browser\agents\<id>`**: not checked in the exe.
4. **Product question for the owner:** with live native views, the user can click inside an agent's page before Take over; only the toolbar waits.
5. **Needs the owner's OK:** CLAUDE.md hard rule 4 wording (Chrome for Testing → system web view). Before release, check the WebView2 loader licence text in `THIRD-PARTY-NOTICES.md`.
6. **Leftovers:** the `BrowserRequest::Input` path; recording still uses the screencast internally; the git-ignored `chrome for testing` folder at the repo root.
7. **ACP open checks** (`docs/plans/M7.5-acp-agents.md`): R4 (Forge MCP tool labels in Plan/Ask) and a real Devin resume.

**Next work, in order** (`docs/plans/M7.5-stabilize.md`, "Build Forge in Forge"):
- (a) the agent-native plan, if not written yet;
- (b) bug 1 above;
- (c) **Forge controls itself:** `forge_ui_snapshot` / `forge_ui_click(ref)` from egui's AccessKit tree, served through `forge mcp-serve`. No canvas needed (no new screen). It replaces screenshot-driven checks;
- (d) S5 palette + S6 source control canvases, one review, no code before approval;
- (e) Hydra from KiroCrew;
- (f) session ledger and memory;
- (g) speed measured;
- (h) S8, S10 sign-off.

**How to work here (owner's standing rules, also in memory):**
- **Build environment:** in Bash, first run `cd /g/Forge && . scripts/forge-env.sh 'G:\Forge\target\lead'`. The release exe is `target\lead\release\forge.exe`.
- **Tests:** run only the touched tests (`cargo nextest run -p <crate> -E 'test(name)'`), never the full suite. Also run `cargo fmt --check`, clippy on the touched crates, and the comment ratchet (`cargo nextest run -p forge-paths -E 'binary(comment_ratchet)'`). New comments usually tip the ratchet: put decisions in DECISIONS.md instead.
- **The owner's own Forge:** the owner runs `G:\Forge\.app\forge.exe`. Never close it or its service. Close only processes you launched: check `ExecutablePath` and start time, close the window with `taskkill /PID <id>` (no `/F`), then stop its service with `target\lead\release\forge.exe daemon --stop`. A running exe blocks the rebuild.
- **Real launches:** announce each one and keep them few (no window spam). Use computer-use only for the clicks of a check: grant `G:\Forge\target\lead\release\forge.exe` by full path, maximise the window first, and treat the title bar as y ≈ 12 in the 1456×819 frame.
- **Data and logs:** the data folder is `%LocalAppData%\Forge` (`forge.db`, `logs\forge.*.log`, `logs\daemon.*.log`). Read the store read-only (`sqlite3` URI `mode=ro` via `python`).
- **Locations:** never touch `G:\rust`; scratch goes in `G:\Forge\.tmp`; nothing written outside `G:\Forge`; no console windows ever.
- **Process:** every bug fix gets a test that fails first. New UI gets a canvas with two proposals first. Commit only when asked; never push or tag. Ask before spawning Forge Hydra heads.

## Start here (handover 2026-12-03 ~13:45, previous Lead's context was full)
The user is away and wants you to **continue autonomously through the roadmap (M7 → M16) until they say they're back**, with a real-`forge.exe` checkpoint test at milestone bundles (next: after M7; then e.g. M8+M9, …). Never push or tag.

**Latest state (after the M7 docs pass; `main` at `1d58313` or later):** **M7 S1–S5 are merged and the independent review is fixed** (12 findings; 8 fixed with tests, 9/10/12 fixed on the UI-link side, #6 `control()` project check deferred to the final audit; `docs/evidence/M7/review.txt`). M7 is ◐ built on Windows (ROADMAP M7 block, plan `docs/plans/M7-browser.md`, decisions D114–D128, CHANGELOG entry). Real headless Chrome passed (`docs/evidence/M7/live-chrome.txt`, `live.txt`). IPC `PROTOCOL_VERSION` is **9**. **Next, in order:** (1) the **post-M7 real-exe checkpoint**: a codex tester head (`role: tester`), at most 3 launches of the release `forge.exe`, scratch data and project under `G:\Forge\.tmp`, launched through `scripts/forge-env` (so the terminal's cargo never touches `G:\rust`), screenshots of the Forge window only, check `git status Cargo.toml Cargo.lock` at the end; it should cover the M7 Browser view (install dialog, Take over, steer, Stop); do not install Chrome anywhere new without the user's folder choice (the dev copy is `G:\Forge\.tools\chrome`); (2) then **M8** (Settings, themes, MCP manager, Planner). **M7 open items:** the per-project persisted `browser.tools` setting is missing (only runtime `BrowserAdmin::SetEnabled`); input-to-frame latency and preset-switch time are NOT measured on real Chrome (no probe; `docs/evidence/M7/latency.txt`), so the two "< 100 ms" ROADMAP lines are unproven on real Chrome; Elements and Recording panes are placeholders; Vault sign-in injection is a seam only (`NoSignIns`); popup folding, JS dialogs, file choosers never ran on real Chrome; the Browser screen and its non-canvas items (list in plan §6) need the user's screenshot sign-off; review #6 and the `NetworkServiceSandbox` trade-off (D115) go to the final security audit; macOS never compiled.

**State (older, at handover):** `main` had M3–M6 built and checkpoint-passed on the real exe on Windows, plus **M7 S1** (browser domain, new `forge-install` crate shared with the CodeGraph installer, Chrome for Testing pins for 158.0.8127.107 *without hashes yet*, private-profile launch, CDP seam, protocol 7). Workspace: 632/633 pass, clippy/fmt clean. The one failure is `forge-app::hydra_e2e lead_spawns_two_heads_both_edit_and_merge_lands_both_diffs` ("lead turn did not end") — it passes alone and in package runs; it times out only under the full parallel workspace run → **deflake it first** (raise the turn wait or make the fake lead deterministic; add the root cause to DECISIONS). A release exe for the user is at `G:\Forge\target\lead\release\forge.exe` (built from `9a7638c`).

**Progress since this section was written (2026-12-03 ~14:00; superseded by "Latest state" above, kept as history):** done and on `main` (`fa6eaaa`): the hydra_e2e deflake (event-driven wait; 3 full workspace runs 634/634), Cursor Build without `--force`, and the Chrome for Testing pins (real sha256 for all three archives; live install + headless CDP proof; win64 Chrome kept at `G:\Forge\.tools\chrome\…`; `NetworkServiceSandbox` disabled to stop C: writes — audit item). Item 1 (data-folder default, D113) is also merged (`522ff9f`; workspace 642 passed, 18 skipped) — items 1–3 are done. **M7 S2 BrowserService is merged too** (`0bb3edb`; workspace 657 passed, 18 skipped, clippy/fmt clean). Nothing is in flight. **Next: M7 S3** (daemon wiring, IPC, MCP browser tools, CLI — after M6's `McpScope`, already on main), **S4** (Browser view to `design/canvases/Browser.dc.html`, own `BrowserPort`), **S5** (acceptance + docs), then the post-M7 real-exe checkpoint. S2 did not run a live real-Chrome end-to-end; do one in S5. If a branch has no finished commit, redo that task from its brief here.

**Do these next, in order (all decided by the user; items 1–4 are done as of M7 S5, see "Latest state" for what is next):**
1. **Data folder default (user decision 2026-12-03, supersedes the first-run picker in D19/D27):** `forge.exe` must open directly. Default data folder = `%LocalAppData%\Forge` (small app state only: settings, daemon pipe/token/lock, SQLite store, logs **capped**). `--data-dir` and the `forge-data-dir.txt` pointer still override; drop the C: confirm box for this default. Anything heavy or growing must never go there: agent TEMP/caches (ProcessFence currently points TEMP into the data folder → move to the project's `.forge/tmp`), downloaded tools (CodeGraph, Chrome → user-chosen tools folder via the install dialogs), browser profiles (project `.forge/`), worktrees (already in project), bench output. Update `docs/LOCAL-FIRST.md`, `DECISIONS.md`, tests (`forge-paths` resolve tests, `forge-app` data_folder tests, fence tests). The user's meaning of "nothing on C:" = no Node/npm stuff, nothing agents create, nothing that bloats C: over time.
2. **Chrome for Testing pins (user approved a one-time download):** download the three 158.0.8127.107 archives (win64, mac-arm64, mac-x64) into `G:\Forge\.tools\cft-pins\`, record sha256 + size in `crates/forge-browser/src/pins.rs` and `docs/evidence/M7/pins.txt`, keep the win64 Chrome extracted at `G:\Forge\.tools\chrome\` for live tests, then run the real-Chrome `#[ignore]` checks once (headless launch shows no window/console, CDP navigate + screencast frame, no writes outside the profile/data folder — use `scripts/c-watch`). Delete the mac archives after hashing.
3. **Cursor:** remove `--force` from Cursor's Build-mode launch (user agreed to the safe default; Cursor CLI isn't installed). Update D61 and the registry snapshot; keep `no_engine_launch_uses_bypass_flags` green.
4. **M7 S2–S5** per `docs/plans/M7-browser.md` (BrowserService, daemon/MCP/CLI wiring, Browser view to `design/canvases/Browser.dc.html`, acceptance). Then real-exe checkpoint, docs, and on to M8 (Settings/themes/MCP manager/Planner) and onward per "What's left".

**How the last Lead ran things (keep doing this):**
- Hydra pair: workers are devin (`role: worker`), architect/docs heads are claude (`role: architect`), real-exe testers are codex (`role: tester`, they have desktop automation). Heads die when the user sends a message; finished work is usually committed — check the head's branch before redoing.
- **Every head builds in its own target dir** (`. /g/Forge/scripts/forge-env.sh 'G:\Forge\target\wt-<id>'`); the Lead verifies merges in `G:\Forge\target\lead`. A shared target dir links stale crates across worktrees (D109).
- Merge heads with plain `git merge <branch>` (the merge tool diffs from the head's original base and fails after main moves). On conflicts, `git merge --abort` and send the head "merge main, keep both sides".
- One plan per milestone by an architect head; parallel worker slices with disjoint files; one independent review pass per milestone bundle (14 real defects found last time); fixes each with a test that fails first; docs head updates ROADMAP/DECISIONS/CHANGELOG/HANDOFF.
- Real-exe testers: scratch under `G:\Forge\.tmp` (the workspace now excludes `.tmp`), never `cargo init` there; launch Forge from a shell with `forge-env.ps1` so the integrated terminal's cargo never touches the user's `G:\rust`; ≤3 launches; screenshots of the Forge window only; check `git status Cargo.toml Cargo.lock` at the end.
- Open items for the user (don't block on them): screenshot sign-off M3–M6; Ask through the claude CLI costs ≈ $0.18/question (claude's own figure) → consider an API-key/other-engine default for Ask; treeboss worktrees live on C: (user's tool); macOS never compiled; CodeGraph never installed (real index unverified); sidebar "Ask model" menu keys off the session engine for pair sessions.

## Read first, in this order
`CLAUDE.md`, `docs/PRODUCT.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `docs/LOCAL-FIRST.md`, `docs/AGENT-TEAM.md`, `docs/DECISIONS.md` (D1–D128; M7's D114–D128 are accepted as built), then `docs/plans/M2-engines.md` for how the engine layer was built and `docs/plans/M4-hydra.md`, `M5-ide.md`, `M6-index.md`, `M7-browser.md` for the milestones after it. The approved UI lives in `design/canvases/` (see `design/README.md`).

## The goal
Forge is a local-first Rust (egui/eframe) desktop app for Windows and macOS. It runs the AI coding CLIs already signed in on the PC (Claude Code, Codex, Cursor, opencode) as a team. It also has an IDE, an agent browser, live artifacts, an SEO app and automations. It has no cloud of its own and puts nothing on C:. The UI must look like the canvases, be fully functional, and be light and very fast.

## Where things stand (main at `1d58313` or later, 2026-12-03)
- **Whole workspace** (last full run, after the M3–M6 checkpoint fixes): `cargo nextest run --workspace` 616 passed, 16 skipped (600 at `e1e3710`); later full runs during M7 S1–S2 reached 657 passed, 18 skipped; M7 S3–S5 and the review were verified on the affected crates only (no whole-workspace count recorded); `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` clean. IPC `PROTOCOL_VERSION` is **11** (D110, D127, D129, D135). Decisions run to **D128** (M7 browser D114–D128; D113 is the small per-user data folder).
- **M7 Agent browser: ◐ built on Windows** (plan `docs/plans/M7-browser.md`, D114–D128, evidence ROADMAP + `docs/evidence/M7/`).
  - `forge-browser` (`BrowserService`, host, tabs, actions, snapshot, policy, steps; own thin CDP client over `tokio-tungstenite`, `FakeCdp` for tests), `forge-install` (shared pinned-archive installer), Chrome for Testing 158.0.8127.107 pinned for win64/mac-arm64/mac-x64; daemon `browser_wire.rs` with `Request::Browser`, `Reply::Browser`, ephemeral `ServerMsg::Browser`, durable `browser.step|tab|control` hub events; 12 MCP `browser_*` tools from `McpScope{heads, browser: BrowserAccess}` (Build/heads Full, Plan/Ask ReadOnly); `forge browser status|install --dest <dir>`; Browser view in `forge-ui/src/browser/**` with `BrowserPort` and `forge-app/src/browser_link.rs` (screenshot `docs/screens/m7-browser.png`, sample data).
  - Proof: `browser_e2e_install_open_drive_takeover_stop` (found and fixed the `BrowserInput::Text` serialization bug), `browser_e2e_navigate_click_assert_over_mcp`, a real headless Chrome run (no window, no console, CDP navigate + screencast frame, no Chrome writes on C:), review fixes with tests that failed before.
  - **Open:** `browser.tools` persisted per-project setting missing; input-to-frame latency and preset-switch time unmeasured on real Chrome; Elements and Recording panes are placeholders; Vault sign-in injection is a seam only; review #6 (`control()` project check) and the `NetworkServiceSandbox` trade-off (D115) deferred to the final audit; user screenshot sign-off pending; post-M7 real-exe checkpoint not run; macOS never compiled.
- **M3–M6 are built and checkpoint-passed on Windows on the real exe; none is signed off by the user, none has run on macOS.** They stay ◐ in the ROADMAP until the user signs off the screenshots, and M6 also until a real CodeGraph install. Two independent passes found defects, all fixed with tests that failed before: the code review of M4–M6 (14 defects, `docs/evidence/M6/review.txt`) and the real-exe checkpoint (run 1 FAIL with 5 defects: Ctrl+S, external-change conflict, gutter marks, cargo colours in the terminal, Hydra heads not created because the pair lead ran on the wrong engine and codex needed MCP approval; fixed in `848f644`, `66fff1e`, `dc5a0d6`, `43e2363`). Run 2 on the real exe passed, including a real Claude-led pair spawning two codex heads, merged by the lead. Summary: `docs/evidence/M6/checkpoint.txt`; reports `docs/evidence/M6/exe-test/REPORT.md` and `run2/REPORT.md`. One partial: the head Diff button showed nothing after the heads had closed (fix in progress).
- **M0 Bootstrap: ☑ on Windows.**
  - 18-crate workspace; Rust 1.100.1 in `G:\Forge\.toolchain`.
  - The egui window with the Forge Dark theme, the 40 px title bar and the logo.
  - No console window: GUI subsystem, checked by a test.
  - `scripts/c-watch` for before/after C: snapshots.
- **M1 Paths, storage, daemon: ☑ on Windows.**
  - `forge-paths`:
    - Data folder resolution: flag > pointer file next to the exe > the platform default. There is no first-run picker; an explicit pointer on C: is confirmed once.
    - `ProcessFence`: every child gets CREATE_NO_WINDOW, and the env is fenced while the user's existing Rust/Android installs are kept.
    - Also `InstallMap`, `cwatch`, and `os.rs`, the only unsafe module.
  - `forge-store`: SQLite with WAL, migrations, and temp_store=MEMORY.
  - `forge-daemon`:
    - Single instance, token, an owner-only named pipe, and a check of the pipe server before the token is sent.
    - An event hub that replays from the store, then goes live.
    - Exits after 10 min idle; `forge daemon --stop` stops it.
  - `forge-app` subcommands: `daemon`, `doctor`, hidden `ping`. The GUI links to the daemon in the background and reconnects.
  - One security review was done and every finding is fixed (D42). The affected tests pass (184/184); workspace clippy and fmt are clean.
- **M2 Engines: ☑ on Windows** (plan `docs/plans/M2-engines.md`, CLI notes `docs/plans/M2-engine-cli-notes.md`, D43–D62, evidence in ROADMAP and `docs/evidence/M2/`).
  - `forge-core::engine`: the common `EngineEvent` stream. `forge-engines`: detection, `CliRegistry` (ReadOnly/Build mode, model, effort, resume per engine; no bypass flags), per-engine parsers, `ProcessRunner` (timeouts, interrupt), `CliBackend`, API-key and loopback Ollama backends.
  - `forge-paths/src/os.rs`: `spawn_in_process_tree` (Windows Job Object from creation; macOS process group). A turn owns its tree.
  - Live on this PC: claude 2.1.280, codex 0.165.0, opencode 2.2.5 run and resume a turn; their shell tools' children have no console. Cursor CLI is not installed (its parser and fixture follow the vendor docs, unverified).
  - The user skipped the M2 security audit; one audit is planned when the app is finished.
- **M3 Agentic mode UI: ◐ built on Windows, waiting for the user** (plan `docs/plans/M3-agentic.md`, D63–D74, evidence in ROADMAP and `docs/evidence/M3/`).
  - On main: S1 contracts/store v2/mode policy, S2 daemon turn service + git checkpoints, S4 transcript engine, S3 theme tokens + single frameless title bar + 3-pane shell + `AgentPort` bridge, S5 sessions/composer/popups/end-to-end wiring, visual polish, review fixes for daemon/git/store (`798a70a`).
  - Proof: `agentic_flow_with_fake_engine` (open project → new session → Plan → Approve → Build → Rewind, real in-process daemon); 10k-message transcript p99 = 507.8 µs CPU frame time (`transcript_10k_frame_budget`, release); Build/Plan/Ask enforced per engine by tests (`launch_modes_match_d61_per_engine`, `plan_turn_launches_read_only`, `ask_turn_launches_read_only`, `build_turn_launches_build`). Screenshots: `docs/screens/m3-agentic-sample.png`, `docs/screens/m3-empty.png`.
  - Decisions from the user (2026-12-03): non-git folders get no checkpoints (never `git init`); Rewind restores files only and the next prompt carries a note; Ask = claude `haiku`, other engines their default, changeable in the session menu. Rewind is refused while any session in the project runs.
  - UI review fixes merged (`549cc6c`): event replay dedup, prompt kept on a failed start, no SQLite on the UI thread, markdown parsed once per frame. Whole workspace: `cargo nextest run --workspace` 383 passed, 14 skipped; clippy and fmt clean; release `target/release/forge.exe` built for the user to test.
  - **Open items:**
    - User screenshot sign-off (the user will test the `.exe`); until then the ROADMAP visual-match box stays ☐ and M3 stays ◐.
    - Cursor Build mode uses `--force`, which Cursor documents as "allow commands unless denied". Unverified (CLI not installed); needs the user's decision.
    - Live `live_ask_cannot_write_{claude,codex,opencode}` are written but not run (they spend quota).
    - The Windows 11 snap-layout flyout over maximise is out of scope (D66).
    - The Heads' worktrees are created by the user's treeboss tool under `C:\Users\andu0\.treeboss\worktrees` (source copies only; build output stays in `G:\Forge\target`); flagged to the user. Forge's own head worktrees (M4) live under `<project>/.forge/worktrees`, never on C:.
    - Ask cost, measured at the checkpoint: the footer shows the cost claude reports, not a unit bug. A 3-token haiku Ask cost `$0.1791` and a 533-token one `$0.1973`: the claude CLI bills about `$0.18` per Ask whatever the length (likely its large system prompt cache-written on each headless call). Cheap Ask needs an API-key backend or another engine; making Ask default to a non-CLI backend when a key exists is the user's decision.
  - **Real-executable rounds (D111):** two runs of the release exe on a scratch project (`docs/evidence/M3/exe-test/REPORT.md`, `run2/REPORT.md` with screenshots). Round 1 found 5 defects (rename deadlock on egui's input lock; transcript empty after restart; OS title bar shown because the frameless flag was inverted; engine picker empty because the daemon's `Engines` reply was never stored; narrow-window clipping), all fixed with tests, merge `8a6196d`. Round 2 passed every step it could verify (single title bar, engine and effort pickers, rename, Ask with cost footer, Plan → Approve → codex Build with checkpoint, Stop, Rewind with branch and index untouched, restart persistence, IDE switch). Window drag, edge resize and the exact narrow size were not verified by automation. Round 2's "FAIL" on step 5 (`hellobye`) was the engine's own edit content, the fixture had no trailing newline; not a Forge defect. Claude hit the user's plan session limit in round 1.
- **M4 Hydra: ◐ built on Windows, real-engine run done at the checkpoint** (plan `docs/plans/M4-hydra.md`, D75–D85, evidence ROADMAP + `docs/evidence/M4/`).
  - `forge-core::hydra` contracts, store v3, `forge-hydra::HeadService` in the daemon (heads are child sessions run by `TurnService`, own Job Object, survive the lead's interrupt), worktrees under `<project>/.forge/worktrees`, merge of `merge-base(HEAD, tip)..tip` as uncommitted changes, escape audit, notices on the lead's next prompt.
  - `forge mcp-serve`: our own JSON-RPC MCP server (hidden subcommand of the GUI exe), attached per engine (claude `--mcp-config`, codex `-c mcp_servers.*`, opencode env `OPENCODE_CONFIG_CONTENT`: **unverified**); cursor cannot lead.
  - UI: live Heads panel, pair chip, head diff view (`docs/screens/m4-heads-sample.png`).
  - Proof: `lead_spawns_two_heads_both_edit_and_merge_lands_both_diffs`, `interrupting_a_head_pauses_it_and_lead_gets_notice`, `head_cannot_write_outside_its_worktree` (real daemon, real `forge.exe mcp-serve` child, fake engines). They found the nested serde tag collision in `Reply::Heads` (protocol 5).
  - Honest limit: on Windows a write outside a head's worktree is **detected**, not OS-prevented (D82); goes to the final audit.
  - Product answers applied: read-only heads run in the lead checkout; no auto-wake of the lead; pair ×N is a hard cap; recipes use each engine's default model (codex had no `gpt-5.5` here).
- **M5 IDE mode: ◐ built on Windows** (plan `docs/plans/M5-ide.md`, D86–D98, evidence ROADMAP + `docs/evidence/M5/`).
  - Shell + Explorer (gitignore dimming, porcelain v2 badges, polling, no `notify`), editor (ropey, virtual painter, tree-sitter, find/replace, conflict-safe save, CRLF/BOM kept), terminal (daemon-owned `portable-pty` + `alacritty_terminal`, hidden ConPTY, tree killed on close, scrollback survives a UI restart), source control (hunk stage/unstage, discard with safety ref, commit, branches), agent/user gutter marks, dev-server button.
  - Proof: 50k-line frame p99 0.155 ms (release, headless CPU layout, `editor_50k_frame_budget`); `staging_hunks_works_on_fixture_repo`. Screens: `docs/screens/m5-ide-sample.png`, `m5-scm-sample.png`.
  - "Terminal runs `cargo build` with colours" is now proven: `cargo_build_output_has_colours` (real PTY, inherited `NO_COLOR`) and the real exe showed green cargo output (`66fff1e`). Ctrl+S, external-change conflict bar and gutter marks were fixed after run 1 (`dc5a0d6`) and passed in run 2.
  - **Open:** terminal frame budget and idle CPU are unmeasured.
- **M6 Code index + benchmark: ◐ built on Windows** (plan `docs/plans/M6-index.md`, D99–D108, evidence ROADMAP + `docs/evidence/M6/`).
  - `Index` trait with `NoIndex`/`CodeGraph`/`FakeIndex`; pinned CodeGraph v1.6.7 installer (sha256, user-chosen folder, C: confirm, zip-slip safe); indexing service (one job at a time, auto-sync, telemetry forced off); `codegraph_explore` via Forge MCP on every turn; `forge index` CLI; `forge-bench` (fake engine by default, real engines need `--yes`, synthetic reports labelled); index chip + install dialog (`docs/screens/m6-index.png`).
  - **Nothing was downloaded.** Real CodeGraph CLI behaviour (plan flags V1–V6) is unverified until the user installs it. The baseline benchmark report is synthetic.
  - Product answers applied: agents cannot install over MCP (they may run `forge index install --dest <dir>` after asking the user where); `.codegraph/` goes into `.gitignore`.
- **Parallel builds (D109):** worktrees sharing one cargo target folder link each other's stale crates (cargo names workspace artifacts by a hash of the path relative to the workspace root). Every worker builds in `G:\Forge\target\wt-<id>`; the Lead verifies in `G:\Forge\target\lead`.
- **Not proven:**
  - macOS code was never compiled or run (M3 adds the frameless chrome and traffic-lights path; M4–M6 add worktrees, PTYs, an installer). CI is manual-only (D26); run `gh workflow run CI --repo nedieanu-alex/forge` only if the user asks.
  - A real run of the code index: CodeGraph was never installed, so a real index and plan flags V1–V6 are unverified. Hydra with opencode as lead or head and opencode's MCP attach; Cursor CLI (not installed). Hydra with claude as lead and codex heads is proven on the real exe.
  - The explicit-pointer C: confirmation box was never shown on screen.
- **Open, noted for later:**
  - macOS: the fence redirects `XDG_DATA_HOME`/`XDG_CONFIG_HOME`, where opencode keeps its sign-in; check before macOS work. `ProcessFence::command()` (std path, used for version probes) still passes `PWD` through; only `spawn_in_process_tree` drops it (D62).
  - The runner's internal event queue is unbounded between the supervisor and the public channel; fine for M2, revisit if a consumer can stall for long.
  - The startup and memory budgets are missed because of GPU driver init (~490 ms, ~220 MB; D24, `docs/evidence/M0/startup.txt`). Revisit in a performance pass.
  - The single merged title bar landed in M3 (D66, supersedes D22); macOS side untested.
- **Git:** everything is committed on `main`; the remote is `origin` (GitHub, private). Never push or tag unless the user asks.
- **Using Forge on Forge (2026-12-04).** The user runs `G:\Forge\.app\forge.exe`, a copy of the release build (git-ignored), so agents inside Forge can rebuild `target\lead\release\forge.exe` while it runs. To move to a newer build: close Forge, then `scripts\update-app.ps1` copies the latest release build into `.app` (it refuses while that copy is running). Both use the same data folder (`%LocalAppData%\Forge`). A rebuilt background service is picked up after Forge restarts (D68). Claude Code inside Forge reads `CLAUDE.md`; Devin and OpenCode do not, so give them the rules in the prompt.

## How the user wants you to work (important)
- **Fast flow.** Build a lot, then test. Run only the affected crates' tests (`cargo nextest run -p <crate>`), not the full suite. At most one `reviewer` pass per milestone, one fix round, then done. No re-review loops. **No per-milestone security audit** (user, 2026-12-03): one full audit when the app is finished (see "What's left"). Real security bugs found along the way are still fixed, each with a test. Don't wait for plan approval unless the plan installs something outside `G:\Forge` or has a real product question; ask those with AskUserQuestion, at most 3, each with a recommended option.
- **Never a cmd/console window**, including grandchildren: engines' subagents must not flash a cmd window (this happens in TreeBoss). Spawn only through `ProcessFence` / `forge_paths::os`. Never use DETACHED_PROCESS or CREATE_NEW_CONSOLE. `crates/forge-paths/tests/no_console.rs` enforces this.
- **No window spam.** Never launch the real app window repeatedly on the user's PC. Tests are headless. Announce any real launch beforehand and keep it to a few.
- **Environment:**
  - Bash agents: `. /g/Forge/scripts/forge-env.sh`. If the tool refuses, export CARGO_HOME, RUSTUP_HOME, TEMP, TMP, RUSTUP_AUTO_INSTALL=0 and CARGO_TARGET_DIR by hand, and put `G:\Forge\.toolchain\cargo\bin` first on PATH.
  - Always verify that cargo resolves to `G:\Forge\.toolchain\cargo\bin`.
  - Never let cargo touch `G:\rust`. It is the user's own toolchain: keep it, never modify it.
  - Never use `/tmp`: Git Bash maps it to C:. Scratch goes under `G:\Forge\.tmp`.
- **Worktrees:** `isolation: worktree` agents start from an OLD commit (origin/main). Every brief must say: "first `git merge --ff-only main` (or `git reset --hard main` if the branch has no commits of its own), check `git log -1`". Give each parallel agent its own `CARGO_TARGET_DIR` (`G:\Forge\target\wt-<slice>`), and verify as the Lead in `G:\Forge\target\lead` (D109: a shared target folder links other worktrees' stale crates). Agents can't commit in the main checkout; merge their branches yourself.
- Give each subagent a short brief that stands on its own. Slices own disjoint files. Never let an agent review its own work. Every bug fix gets a test.

- **Who writes the code:** Hydra/Devin heads were killed every time the user sent a message while they worked (2026-12-03), and the user then asked the Lead to code directly. Ask the user once, at the start, how they want the work run (Lead codes directly, Claude Code subagents in worktrees, or Hydra heads). Whatever runs it: commit as soon as a slice is green.
- **Design:** the canvases in `design/canvases/` are approved; build every screen to them. Anything a canvas does not show (or a change to what it shows) needs a canvas board first and the user's approval (user's global rule).

## What's left until the app is finished
Work through the ROADMAP in order, **one milestone at a time**: plan (`docs/plans/Mx-*.md`), build in slices, affected tests + fmt + workspace clippy, check off the acceptance criteria with evidence in ROADMAP + `docs/evidence/Mx/`, decisions in `DECISIONS.md`, a CHANGELOG entry, commit. Then **stop and ask the user to try it** before starting the next milestone (ROADMAP rule). Keep this file's "Where things stand" current at every milestone end.

1. **M3 — Agentic mode UI: built, review-fixed and exe-tested twice; waiting for the user's screenshot sign-off** (`Main.dc.html`). Evidence in ROADMAP and `docs/evidence/M3/`.
2. **M4 — Hydra: built and checkpoint-passed** (fake-engine acceptance tests plus a real Claude-led pair with two codex heads on the real exe; see ROADMAP). Still to do: the user's screenshot sign-off, the head Diff button after heads close (fix in progress), opencode's MCP attach check. Lessons kept: a head survives the lead's interrupt, heads commit early, merge works after a head merged main (all have tests).
3. **M5 — IDE mode: built and checkpoint-passed** (see ROADMAP). Cargo colours, Ctrl+S, conflict bar and gutter marks proven on the real exe. Still to do: the user's sign-off, terminal frame and idle-CPU measurements.
4. **M6 — Code index + benchmark: built** (see ROADMAP). Still to do: the user installs CodeGraph (asking where), then verify V1–V6, run a real-engine benchmark for real numbers.
5. **M7 — Agent browser: built, review-fixed; waiting for the post-M7 real-exe checkpoint and the user's screenshot sign-off** (`Browser.dc.html`, 2). Plan `docs/plans/M7-browser.md`, decisions D114–D128 in `docs/DECISIONS.md`, evidence in ROADMAP and `docs/evidence/M7/`. Chrome for Testing is installed only on request into a folder the user picks; the pins were computed from a one-time user-approved download (done). Still to do: the real-exe checkpoint (see "Latest state"), measure input-to-frame latency and preset-switch time on real Chrome (a probe is needed), the persisted `browser.tools` setting, Elements and Recording panes, Vault sign-in injection (Vault milestone).
6. **M8 — Settings, themes, MCP manager, Planner** (`SettingsAppearance.dc.html`, `Planner.dc.html`, 2). Settings pages for anything without a canvas need a canvas first.
7. **M9 — Artifacts** (`Artifacts.dc.html`, 3). `wry` host, canvas MCP tools, token cost per edit. Write our own code (CLAUDE.md rule 5: no code from Anthropic's artifact canvas).
8. **M10 — Evidence + REA** (`Evidence.dc.html`, 2). REA installed only on request, user-chosen folder.
9. **M11 — SEO app** (`SEO.dc.html`, 3). Search Console/GA4 only through the user's own OAuth client; no network call without a configured source.
10. **M12 — Automations** (`Automations.dc.html`, 3). Release-to-production example end to end against a local fake server.
11. **M13 — Remote access + phone UI** (`SettingsRemote.dc.html`, `Phone.dc.html`, 2). Off by default, one interface, QR pairing, default-deny routes. Its "security-auditor sign-off" moves into the final audit below.
12. **M15 — Emulators** (2). Android SDK/AVD only in the chosen folder (ask before installing); iOS needs a Mac (macOS CI runner).
13. **M16 — 3D LOD index** (3–4). Per `docs/INDEX-3D.md`; switch the default index only if it wins.
14. **Finish line, before packaging:**
    - **One full security audit** of the whole app (processes and Job Objects, IPC, MCP server, Vault, browser sign-ins, automations with deploy keys, remote access/pairing, network consent), one fix round, each fix with a test.
    - **macOS proof:** run the manual CI (`gh workflow run CI --repo nedieanu-alex/forge`, D26) after asking the user; fix macOS compile/test failures. Check the open macOS item above (opencode sign-in under redirected XDG folders).
    - **Performance pass:** the startup/memory budgets (D24), transcript and list virtualization, idle CPU ≈ 0.
    - **Cursor CLI:** if the user installs `cursor-agent`, record real fixtures and verify its parser and its Build-mode `--force` (D61).
15. **M14 — Packaging, updates, doctor** (1), last. Velopack Windows Setup/MSI with folder choice, macOS `.app` + `.dmg`; update check only when enabled; crash reports into the data folder. Accept: a fresh install on a clean Windows VM writes nothing to C: beyond the documented exceptions (the user provides the VM).

**Needs the user along the way:** where to install each optional tool (CodeGraph, REA, Android SDK); their own Google OAuth client (M11); a Tailscale setup to test (M13); a clean Windows VM (M14); a Mac or the macOS CI run (M15, macOS proof); screenshot sign-off for every screen.

**Open items waiting on the user (as of the M4–M6 checkpoint):**
- Screenshot sign-off for M3, M4, M5 and M6 (`docs/screens/`, exe screenshots in `docs/evidence/M3/exe-test/run2/` and `docs/evidence/M6/exe-test/run2/`); the ROADMAP visual-match boxes stay ☐ until then.
- Ask cost through the claude CLI is about `$0.18` per Ask whatever its length (measured at the checkpoint, `docs/evidence/M6/checkpoint.txt`). Decide whether Ask should default to an API-key backend or another engine when a key exists.
- Cursor Build mode `--force` (D61): keep, or require the user's confirm; Cursor CLI is not installed.
- The user's treeboss tool puts its own git worktrees on `C:\Users\andu0\.treeboss\worktrees` (source copies; not Forge, flagged; still open).
- macOS: nothing from M3–M6 has been compiled there; the manual CI run needs the user's OK (D26).
- CodeGraph was never installed: a real index is unverified. Where to install it (M6 stays unproven against the real CLI until then).
- M7: screenshot sign-off of the Browser screen (`docs/screens/m7-browser.png`) including the items the canvas does not show (plan §6 list); the agent browser now runs on WebView2 (D133, D153); Chrome for Testing is no longer used.
- Sidebar "Ask model" menu still keys off the session engine for pair sessions (it should key off the lead engine the recipe chose).
- Unverified engine flags: opencode's `OPENCODE_CONFIG_CONTENT` MCP attach and scoped `permissions` in a real run, Cursor's flags, the live `live_ask_cannot_write_*` tests (they spend quota).
- Tester side effects to know about: run 1's terminal cargo used the user's `G:\rust` cargo home and touched `G:\rust\cargo\.global-cache` (Forge launched without the Forge env; D40); run 1's `cargo init` under `G:\Forge\.tmp` added a member to Forge's `Cargo.toml` (reverted; `exclude = [".tmp"]` being added). Test agents must launch Forge through `scripts/forge-env`.

Start by reading the docs above. M7 is built: run the post-M7 real-exe checkpoint (codex tester head, at most 3 launches, scratch under `G:\Forge\.tmp`, launch through `scripts/forge-env`), then plan M8 with the `architect` head (`docs/plans/M8-*.md`) and continue. Ask the user how they want the work run (Lead codes directly, subagents in worktrees, or Hydra heads) if that was not already decided.

## Next session (written 2026-12-05)

- AN3/AN4: waves 1 to 3 and the clean-ups are on main; wave 4 (H1 hand-off and fork, C1 compaction), wave 5 (T1, T2) and the docs pass remain. Plan: `docs/plans/AN3-AN4-catalogue.md`. AN5 is skipped by the owner.
- Owner approved (2026-12-05): the architect writes an agent-side addendum for M8 to M16 (catalogue entries, classes and scopes per milestone; plugins and artifacts add catalogue entries instead of their own tools; amended acceptance criteria). Hard rule 11 in `CLAUDE.md` states the standing rule.
- Docs pass owes D-rows for: store schema 6 (settings tombstones), the turn-end race fix, AN5 skipped, hard rule 11.
