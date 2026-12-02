# M0 — Bootstrap: plan

Author: architect · 2026-12-02 · Status: **approved by the user 2026-12-02**, with the decisions in §0 (they override anything below)

## 0. User decisions (2026-12-02)

| Q | Decision |
|---|---|
| 1 | Pin the toolchain to `1.100.1`. |
| 2 | **Fonts are in M0.** The user wants the app to look like the canvas, fully functional, light and very fast. Embed only the weights the UI uses, as static TTFs with their OFL licence files: Inter 400/500/600, JetBrains Mono 400, and Geist 600 if the wordmark is drawn. Fetch the single TTF files (not the ~45 MB zips) from the projects' official GitHub releases into `.tools\downloads\`, keeping about 1–1.5 MB in `crates/forge-ui/assets/fonts/`. eframe's `default_fonts` feature goes off if nothing needs it. **Sources (Lead checked via `gh api`, 2026-12-02):** Inter v4.1 ships static TTFs only inside `Inter-4.1.zip` (32.1 MB, https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip); the repo has only `InterVariable.ttf`. So the zip is downloaded once to `.tools\downloads\`, the three static TTFs + `LICENSE.txt` are extracted, and the zip is deleted. JetBrains Mono v2.304: `fonts/ttf/JetBrainsMono-Regular.ttf` (267 KB) + `OFL.txt` straight from the tagged repo. Geist v1.9.2 `fonts/Geist/ttf/Geist-SemiBold.ttf` (124 KB) only if a wordmark is drawn (not in the M0 title bar, so skipped). SHA-256 of every kept file goes into `crates/forge-ui/assets/fonts/SOURCES.md`. |

**API corrections from the researcher (eframe/egui 0.38.0):**
- `eframe::App` requires `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)`; optional `fn logic(&mut self, ctx, frame)`. `update` is gone (since 0.34).
- Screenshot is `ViewportCommand::Screenshot(ScreenshotCallback)` / `Context::request_screenshot`; there is **no** `Event::Screenshot` variant. Read the source before writing `screenshot.rs`.
- Icon type is `egui::IconData`; the PNG helper path is unconfirmed.
- Dark native title bar: likely `ViewportCommand::SetTheme(SystemTheme)`; unconfirmed whether it sets DWM dark mode.
- eframe 0.38 default features: accesskit, clipboard, default_fonts, links, system_fonts, wayland, web_screen_reader, wgpu, winit/default, x11. MSRV 1.95. Deps: egui-wgpu 0.38, winit 0.30.13, image 0.25.10.
- Unconfirmed items (wgpu fallback adapter fields, `install_image_loaders`, `Image::tint` on SVG, variable fonts) are settled by **reading the crate source in `G:\Forge\.toolchain\cargo\registry\src\`** once slice A has fetched it. Never guess an API.
- Leads only: egui #8772/#8918 report parallel `egui_kittest` runs crashing on Windows WARP. If fallback 2 is used, run those tests serially.
| 3 | **Yes**: push `main` to `nedieanu-alex/forge` (private) so CI runs. Push only; no tags, releases or publishing. Remote added by the Lead when CI is ready to run. |
| 4 | No `--data-dir`: log to stderr only and write no files (the Lead's call; the user deferred). M1 adds the first-run data-folder picker. |
| 5 | Yes: create `.claude/settings.local.json` (git-ignored) with `G:\Forge\.toolchain\cargo\bin` first on PATH; the user restarts Claude Code. **Superseded after the restart:** Claude Code's settings `env` only adds variables the PC doesn't already set (`CARGO_TARGET_DIR` appeared; `CARGO_HOME`, `RUSTUP_HOME`, `TEMP` and `PATH` kept the user's values). `settings.local.json` was removed. Every shell now loads **`. G:\Forge\scripts\forge-env.ps1`** (Git Bash: `. /g/Forge/scripts/forge-env.sh`; worktrees pass `-TargetDir <worktree>\target`) before any cargo or rustup command. The script sets CARGO_HOME, RUSTUP_HOME, TEMP, TMP, CARGO_TARGET_DIR and RUSTUP_AUTO_INSTALL=0, and puts `.toolchain\cargo\bin` first on PATH with `G:\rust\*` removed. Then `scripts\check-toolchain.ps1` must pass. **Incident, 2026-12-02 22:41:** a Bash-only agent ran `powershell -Command ". forge-env.ps1; cargo build"`. Execution policy blocks dot-sourcing `.ps1` there, so cargo fell back to the user's `G:\rust` install: rustup auto-installed 1.100.1 into `G:\rust\rustup` and crates landed in `G:\rust\cargo\registry`. **Rule:** Bash agents use `. /g/Forge/scripts/forge-env.sh '<target>' && command -v cargo` and require `/g/Forge/.toolchain/cargo/bin/cargo` before any cargo command. PowerShell-tool agents confirm `(Get-Command cargo).Source` the same way. Never call `powershell -Command`/`-File` from Bash for env setup. |
| 6 | Yes: GPU driver shader caches (`%LocalAppData%\D3DSCache`, `NVIDIA\DXCache`, …) go into LOCAL-FIRST's "may still touch C:" list and the c-watch noise file. |
| 7 | Native OS title bar, switched to **dark** (winit window theme), above our 40 px bar. The canvas draws no window controls. Frameless chrome is reconsidered in M3. **User feedback after seeing M0 (2026-12-02):** two stacked bars (the native title bar plus ours) don't look good. They want one bar: either our switches up in the title bar, or no Windows border. "Just note this": not M0 work. Plan it as frameless custom chrome (our 40 px bar *is* the title bar: drag to move, double-click to maximise, our own min/max/close, resize edges, Windows 11 snap layouts, macOS traffic lights inset) in the milestone that builds the full title bar (M3), or earlier if the user asks. |
| 8 | Title-bar logo = **the exact inline SVG from the canvas** (`Main.dc.html`: flat `#FF5A1F` anvil with two sparks, viewBox `2 -10 100 100`), saved as `design/logo/forge-logo-titlebar.svg`. Use that file, not `forge-logo-small.svg`. |
| 9 | Leave `G:\rust` and `%UserProfile%\.cargo`, `.rustup` untouched; list them as pre-existing in the noise file. |
| 10 | Proprietary: `license = "LicenseRef-Proprietary"`, `publish = false`; cargo-deny `[licenses.private] ignore = true` for our own crates. |

**No console windows, ever (user, 2026-12-02).** `forge.exe` is built with `windows_subsystem = "windows"` in every profile. From M1 on, every child process Forge starts on Windows uses `CREATE_NO_WINDOW`, set in one place (ProcessFence) and covered by a test. CLI subcommands attach to the parent console rather than creating one. CI starts the GUI exe with `Start-Process -Wait -PassThru`.

Standing UI principle from the user: no fake data or dead controls. Anything not built yet is shown **disabled**, never as a working-looking mock.

## 1. Goal and acceptance criteria

Goal: a pinned Rust toolchain inside `G:\Forge`, a Cargo workspace with every crate from `docs/ARCHITECTURE.md`, green fmt/clippy/nextest/deny locally and in CI, and `forge` opening an egui window with the Forge Dark title bar. Proof that nothing was written outside `G:\Forge`.

Criteria copied from `docs/ROADMAP.md` › M0, each with the evidence that will prove it:

| # | Criterion (verbatim) | Evidence |
|---|---|---|
| 1 | Rust installed **inside** `G:\Forge\.toolchain` (`rustup-init --no-modify-path`, `RUSTUP_HOME`/`CARGO_HOME` from `.claude/settings.json`). If MSVC Build Tools are missing, stop and ask the user. | `scripts\check-toolchain.ps1` output saved to `docs/evidence/M0/toolchain.txt`: `rustup show home` = `G:\Forge\.toolchain\rustup`, `(Get-Command cargo).Source` under `G:\Forge\.toolchain\cargo\bin`, `rustc -Vv`, `cargo nextest --version`, `cargo deny --version`, `HKCU\Environment\Path` unchanged (diffed). Build Tools: already present (Lead verified). |
| 2 | Cargo workspace with all crates from `docs/ARCHITECTURE.md` as empty shells; `rust-toolchain.toml` honoured. | `cargo metadata --no-deps --format-version 1` → 18 package names listed in `docs/evidence/M0/workspace.txt`; `rustc -V` inside the repo = pinned version. |
| 3 | `cargo fmt`, `clippy -D warnings`, `cargo-nextest` (installed into `.toolchain`), `deny.toml` (licences: allow MIT/Apache-2.0/BSD/ISC/Zlib/MPL-2.0; deny copyleft for linked code). | Output of `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace`, `cargo deny check` → `docs/evidence/M0/checks.txt`. |
| 4 | GitHub Actions CI: fmt, clippy, nextest on `windows-latest` + `macos-latest`; cache `target`. | `.github/workflows/ci.yml`; green run URL (needs the push — see Q3). |
| 5 | `forge-app` opens an egui window with the title bar (logo from `design/logo/`, app switch, placeholder project menu) and the **Forge Dark** theme tokens from `docs/DESIGN.md`. Window icon = `design/logo/forge.ico` / PNGs. | Tests `forge_dark_matches_design_md`, `no_hardcoded_colours_outside_theme`, `title_bar_is_40px_with_three_apps`, `logo_svg_loads`, `window_icon_png_decodes`; local screenshot `docs/screens/m0-windows.png`. |
| 6 | `tracing` to a rolling file in a data folder passed by flag (no AppData). | Tests `file_log_lands_in_data_dir_logs`, `no_data_dir_means_no_files`; grep proof (local-first-guard) of no `APPDATA`/`LOCALAPPDATA`/`dirs::`/`home_dir` in the code. |
| A1 | **Accept:** `cargo run -p forge-app` shows the window with logo on both OSes in CI artefacts | CI artefacts `forge-window-Windows.png` and `forge-window-macOS.png`, plus each run's log file. Downloaded with `gh run download` to `docs/screens/m0/`. |
| A2 | CI green | Run URL plus both job summaries in `docs/evidence/M0/ci.txt`. |
| A3 | nothing created outside `G:\Forge` (checked with a before/after listing of `%LocalAppData%`, `%AppData%`, `%UserProfile%`) | `scripts\c-watch.ps1` diffs (§7) → `docs/evidence/M0/c-watch-*.txt`, unexplained NEW entries = 0. |

Plus CLAUDE.md rule 7, and a `docs/CHANGELOG.md` note.

## 2. Installs and downloads (everything M0 fetches)

Nothing in this table is fetched before the user's OK. Sizes are approximate.

| # | What | Version / how it's pinned | Source | Size | Destination | Why |
|---|---|---|---|---|---|---|
| 1 | `rustup-init.exe` | The latest at install time. Its SHA-256 is checked against the `.sha256` file next to it, and the version is recorded in `toolchain.txt`. | https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe (+ `.sha256`) | ~13 MB | `G:\Forge\.tools\downloads\rustup-init.exe` | Installer. Run with `-y --no-modify-path --profile minimal --default-toolchain none`, with `CARGO_HOME`/`RUSTUP_HOME`/`TEMP`/`TMP` set to G:. |
| 2 | rustup and the proxies (`cargo`, `rustc`, `rustfmt`, `cargo-clippy`…) | Same as #1 | Installed by #1 | ~15 MB | `G:\Forge\.toolchain\cargo\bin\` | Toolchain manager |
| 3 | Rust toolchain `x86_64-pc-windows-msvc` (rustc, cargo, rust-std), profile minimal | **Recommended: pin `channel = "1.100.1"`** in `rust-toolchain.toml` (Q1). MSRV is the same as the pin. | static.rust-lang.org | ~100 MB download, ~600 MB on disk | `G:\Forge\.toolchain\rustup\toolchains\1.100.1-x86_64-pc-windows-msvc\` | Compiler |
| 4 | Components `rustfmt`, `clippy` | Follow the toolchain pin | static.rust-lang.org | ~12 MB | Same toolchain folder | Rule 7 checks |
| 5 | cargo-nextest | **0.9.152, prebuilt** (exact-version URL from nexte.st "Release URLs", SHA-256 checked) | https://get.nexte.st/0.9.152/windows (zip) | ~5 MB | `G:\Forge\.toolchain\cargo\bin\cargo-nextest.exe` | Test runner |
| 6 | cargo-deny | **0.22.2, prebuilt**, SHA-256 checked | https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.2/cargo-deny-0.22.2-x86_64-pc-windows-msvc.tar.gz | ~10 MB | `G:\Forge\.toolchain\cargo\bin\cargo-deny.exe` | Licence, bans and advisory checks |
| 7 | RustSec advisory DB (cargo-deny clones it on its first `check advisories`) | Latest when the check runs | https://github.com/rustsec/advisory-db | ~30 MB | `G:\Forge\.toolchain\cargo\advisory-dbs\` | `cargo deny check advisories` |
| 8 | crates.io sparse index and crate sources (≈350–450 crates, mostly the wgpu stack). Exact versions are locked in `Cargo.lock`, which is committed. | See #9–#18 | https://index.crates.io, https://static.crates.io | ~200 MB | `G:\Forge\.toolchain\cargo\registry\` | Build |
| 9 | `eframe` (default-features = false; features `wgpu`, `accesskit`, `default_fonts`) | `0.38.0` (released 2026-12-01; fallback 0.37.0, see risks) | crates.io | in #8 | — | Window and renderer. `persistence` stays **off**, because it would write `app.ron` to AppData. `system_fonts` stays off so screenshots are deterministic. |
| 10 | `egui` | `0.38.0` | crates.io | in #8 | — | UI (forge-ui) |
| 11 | `egui_extras` (default-features = false, feature `svg`, which pulls in resvg/usvg/tiny-skia) | `0.38.0` | crates.io | in #8 | — | Renders `forge-logo-small.svg` and the app-switch icons at any DPI |
| 12 | `image` (default-features = false, feature `png`) | `0.25.10` (already in eframe's tree) | crates.io | in #8 | — | Encodes the `--screenshot` PNG |
| 13 | `tracing` | `0.1.44` | crates.io | in #8 | — | Logging API |
| 14 | `tracing-subscriber` (features `fmt`, `std`) | `0.3.23` | crates.io | in #8 | — | stderr and file layers |
| 15 | `tracing-appender` | `0.2.5` | crates.io | in #8 | — | Daily rolling file and non-blocking writer |
| 16 | `clap` (features `derive`, `std`, `help`, `usage`, `error-context`) | `4.6.10` | crates.io | in #8 | — | `--data-dir`, `--screenshot`, `--exit-after-frames`, `--log-level` |
| 17 | `thiserror` | `2.0.21` | crates.io | in #8 | — | Library errors (forge-paths) |
| 18 | `anyhow` | `1.0` (the latest 1.0.x when the lock file is created) | crates.io | in #8 | — | Binary edge only |
| 19 | Build output | — | local | ~3–5 GB (dev, wgpu) | `G:\Forge\target\`, plus one `target\` per worktree (§8) | Build |
| 20 | Fonts Inter, JetBrains Mono, Geist (OFL) | **Not in M0 (recommended; Q2).** If the user wants them now: pinned release tags, about 45 MB of zips, of which ~1.5 MB of TTFs is kept. | github.com/rsms/inter, github.com/JetBrains/JetBrainsMono, github.com/vercel/geist-font | — | Zips in `G:\Forge\.tools\downloads\`, TTFs and OFL.txt in `crates/forge-ui/assets/fonts/` | DESIGN.md type. M0 uses egui's bundled default fonts. |
| 21 | CI artefacts (screenshots and logs) | Per run | the user's own repo, via `gh run download` | <2 MB | `G:\Forge\docs\screens\m0\` | Evidence for A1 (only after Q3) |

**CI, on GitHub's runners only (nothing on the user's PC):** `actions/checkout@v7`, `Swatinem/rust-cache@v2` (v2.9.3), `taiki-e/install-action@v2` (prebuilt nextest 0.9.152 and cargo-deny 0.22.2, checksum-verified), `actions/upload-artifact@v7`. All actions are **pinned by commit SHA**, with the tag in a comment. The toolchain 1.100.1 comes through the runner's preinstalled rustup, which reads `rust-toolchain.toml`. CI also downloads the crates and the advisory DB.
Not downloaded: Visual Studio Build Tools (already installed), Mesa, Sysinternals, winresource/embed-resource (exe icon resource moves to M14).

## 3. Workspace layout (slice A)

```
Cargo.toml            [workspace] members = ["crates/*"], resolver = "3"
                      [workspace.package] edition = "2024", rust-version = "1.100", license = "<Q: user's licence; placeholder 'Proprietary' + publish = false>", version = "0.1.0"
                      [workspace.dependencies] every crate in §2 #9–#18, versions exact ("=0.38.0" for egui family; caret for the rest + Cargo.lock)
                      [workspace.lints.rust]   unsafe_code = "deny", rust_2024_compatibility = "warn"
                      [workspace.lints.clippy] unwrap_used = "deny", expect_used = "deny", dbg_macro = "deny", todo = "deny", unimplemented = "deny"
                      [profile.dev] debug = "line-tables-only"   [profile.dev.package."*"] opt-level = 1   (smaller target, faster egui)
clippy.toml           allow-unwrap-in-tests = true, allow-expect-in-tests = true
rustfmt.toml          edition = "2024", style_edition = "2024"   (stable options only)
.gitattributes        * text=auto eol=lf ; *.png *.ico binary      (no CRLF fmt drift on windows-latest)
.gitignore            + /.claude/settings.local.json, /.claude/worktrees/, /docs/evidence/**/raw/
.config/nextest.toml  [profile.default] fail-fast = false ; [profile.ci] failure-output = "immediate-final", junit.path = "junit.xml"
deny.toml             (slice D) see §6
rust-toolchain.toml   channel = "1.100.1", components = ["rustfmt","clippy"], profile = "minimal"
crates/<18 crates>    forge-paths forge-core forge-store forge-daemon forge-engines forge-hydra forge-git forge-mcp
                      forge-index forge-browser forge-canvas forge-evidence forge-seo forge-auto forge-remote
                      forge-vault forge-ui forge-app
```
- Each shell has a `Cargo.toml` (`[lints] workspace = true`, `publish = false`) and a `src/lib.rs` that holds only a `//!` doc line taken from the ARCHITECTURE table. They get **no placeholder tests**. Real tests in forge-paths, forge-ui and forge-app give nextest something to run.
- `forge-app` is the package; its binary is `[[bin]] name = "forge"` (ARCHITECTURE: one binary `forge`). `cargo run -p forge-app` still works.
- **No `.cargo/config.toml`.** `CARGO_TARGET_DIR` comes from the environment (§8), and nothing points outside `G:\Forge`.
- Slice A writes the dependency lists for forge-paths, forge-ui and forge-app, and creates `Cargo.lock`. Later slices never touch a `Cargo.toml` or `Cargo.lock`, which prevents merge conflicts. If a later slice needs a new dependency, the Lead adds it.

## 4. forge-app and forge-ui: the M0 window

**Renderer: `wgpu`** (eframe's default). It uses DX12 on Windows and Metal on macOS. On a Windows CI runner with no GPU, DX12 falls back to WARP (the Microsoft Basic Render Driver). `glow` is rejected: without a GPU driver, Windows only offers GDI OpenGL 1.1, which egui_glow can't use. egui's own CI runs its wgpu snapshot tests on `macos-latest` "because it will run with an actual GPU" (checked: egui `.github/workflows/rust.yml`).

**forge-ui** (it owns the look):
- `theme.rs`: `pub struct Theme { pub colors: Colors, pub radii: Radii, pub space: Spacing, pub sizes: Sizes, pub text: TextSizes }` and `Colors { bg, panel, surface, surface_2, hover, selected, border, border_strong, border_focus, text, text_2, text_muted, ok, warn, error, review, primary_bg, primary_text, ember, ember_light, bone }` (all `egui::Color32`). `Sizes { title_bar: 40.0, activity_bar: 46.0, status_bar: 24.0, button: 28.0, icon_button: 30.0 }`, radii 6/7/8/9/10/12, and the spacing scale from DESIGN.md. Then `impl Theme { pub fn forge_dark() -> Self; pub fn apply(&self, ctx: &egui::Context) }`, which maps the tokens onto `egui::Visuals` and `Style`. **`theme.rs` is the only file allowed to build a `Color32` from numbers.**
- `assets/icons/{code,seo,automations}.svg`: small stroke icons drawn from the canvas paths, with `stroke="#FFFFFF"` so that `Image::tint(theme.colors.x)` can colour them.
- `shell.rs`: `pub enum AppKind { Code, Seo, Automations }` and `pub struct Shell { theme: Theme, app: AppKind }` with `pub fn new(ctx: &egui::Context) -> Self` (installs the egui_extras loaders and applies the theme) and `pub fn show(&mut self, ctx: &egui::Context) -> ShellOutput`. The body is an empty `bg` panel with a muted line: "Open a project to start" (placeholder copy).
- `title_bar.rs`: `pub fn title_bar(ui: &mut egui::Ui, theme: &Theme, app: &mut AppKind) -> TitleBarOutput { pub rect: egui::Rect, pub app_rects: [egui::Rect; 3] }`. This is a `TopBottomPanel` exactly 40 px high, `panel` fill, a 1 px `border` bottom line and 10 px side padding with an 8 px gap. Left to right:
  - **Logo:** `design/logo/forge-logo-small.svg` at 20 px. It is `include_bytes!` from `design/logo/` (one source of truth) and loaded through egui_extras' svg loader (resvg), so it stays sharp at any DPI. See Q8 on which logo variant to use.
  - **App switch:** a segmented control with "Code", "SEO" and "Automations" and 13 px icons, 12 px text, a 2 px pad, radius 8, the `border_strong` border and a `#121213` background (that one-off canvas value becomes a token, `seg_bg`, flagged as approximate). The active item uses `selected`/`border_strong` with white text. Clicking switches `AppKind`; only the label changes in M0.
  - **Project menu placeholder:** a borderless 600-weight 12.5 px button "No project ⌄". It opens a popup that follows ProjectMenu.dc.html (radius 10, `surface_2`, `border_strong`): the header "SWITCH PROJECT", "No project · plain chats", a divider, "Open folder…", "Clone repository…", "New project… · website · app · game", a divider, then "Link an SEO site to this project…". All items are disabled (M1+). The canvas's project names are sample data and are **not** shipped.
  - Branch chip, Agentic|IDE, search, agent browser, layout toggles and Settings are **out of M0** (M3/M8).
- **Window chrome:** native OS decorations stay on, and our 40 px bar is the first row of the content (Q7).

**forge-app** (wiring; the edge of the binary uses `anyhow`):
- `cli.rs`: `#[derive(clap::Parser)] pub struct Cli { --data-dir <PATH>: Option<PathBuf>, --screenshot <PNG>: Option<PathBuf>, --exit-after-frames <N>: Option<u32> (default 30 when --screenshot is set), --log-level <LEVEL> (default "info") }`.
- `logging.rs`: see §5.
- `main.rs`: parse the CLI, set up logging, then `eframe::run_native("Forge", NativeOptions { viewport: ViewportBuilder::default().with_title("Forge").with_inner_size([1440.0, 900.0]).with_min_inner_size([960.0, 600.0]).with_icon(icon), ..}, ..)`. Persistence is never enabled.
- **Window icon:** `eframe::icon_data::from_png_bytes(include_bytes!(…/design/logo/forge-256.png))`, to be confirmed for 0.38 by the researcher. eframe applies it to the taskbar and title on Windows and to the Dock icon on macOS (unbundled run). M0 needs no `#[cfg]` code. `forge.ico` stays the source for the **exe resource**, which comes in M14 packaging, because that needs a build-dependency.
- `screenshot.rs`: in screenshot mode, at frame N it sends `ViewportCommand::Screenshot(UserData::default())`. On `Event::Screenshot { image, .. }` it writes the PNG with `image` and then sends `ViewportCommand::Close`. A **20 s wall-clock watchdog** exits with code 2 if no image arrived, so CI fails instead of hanging. The researcher confirms the exact 0.38 API (`App::update` vs `App::ui`, the event shape).

## 5. Logging

- forge-paths gets its first, tiny API (M1 extends it): `pub struct DataDir(PathBuf)` with `pub fn from_flag(p: &Path) -> Result<DataDir, PathsError>` (makes it absolute against the current dir, creates it if missing, and rejects a path that is a file), `pub fn root(&self) -> &Path` and `pub fn logs_dir(&self) -> Result<PathBuf, PathsError>` (`<root>/logs`, created). Plus `#[derive(thiserror::Error)] pub enum PathsError { Create { path, source }, NotADirectory(PathBuf), CurrentDir(io::Error) }`. No other crate joins paths.
- `forge-app::logging::init(data: Option<&DataDir>, level: LevelFilter) -> anyhow::Result<LogGuard>` always logs to stderr. With a DataDir it also writes `RollingFileAppender` (daily, prefix `forge`, suffix `log`, `max_log_files(14)`) under `<data-dir>/logs/` through `non_blocking`. The `WorkerGuard` lives in `LogGuard` until `main` returns. For testing it is split into `fn file_layer(dir: &Path) -> (impl Layer, WorkerGuard)`.
- **No `--data-dir`:** it logs to **stderr only and writes no file anywhere**. There is no AppData fallback, and the first log line says "no --data-dir: file logging off". The docs don't settle this (M1 adds the first-run picker), so it is Q4.
- CI and local runs pass `--data-dir` (`$RUNNER_TEMP/forge-data` in CI; `G:\Forge\.tmp\forge-data` locally).

## 6. CI (`.github/workflows/ci.yml`) and deny.toml

- Triggers are `push` and `pull_request`. Jobs run on a matrix of `os: [windows-latest, macos-latest]`, with `permissions: contents: read` and `concurrency` set to cancel superseded runs.
- Steps: checkout → `rustup show` (installs the toolchain pinned in rust-toolchain.toml) → rust-cache (caches `~/.cargo` and `target`; key = OS + lock hash) → install-action (nextest, cargo-deny) → `cargo fmt --check` → `cargo clippy --workspace --all-targets -- -D warnings` → `cargo nextest run --workspace --profile ci` → `cargo deny check` (Windows leg only; it is the same on both) → **window proof**:
  `cargo run -p forge-app -- --data-dir "$RUNNER_TEMP/forge-data" --screenshot "$RUNNER_TEMP/shots/forge-window-${{ runner.os }}.png" --exit-after-frames 30`, with `timeout-minutes: 5`. The **c-watch** script (§7) runs around this step to show that the app itself writes nothing to the home or system folders. Then `upload-artifact` (with `if: always()`) uploads the shots, `forge-data/logs` and `junit.xml`.
- **Headless feasibility:**
  - windows-latest has no GPU. It is expected to run an interactive desktop session at 1024×768 with WARP for DX12. **Unverified until the first run.** The window is sized by the OS; the screenshot is whatever the framebuffer holds.
  - macos-latest (arm64 VM) has a paravirtual Metal device. egui runs its wgpu tests there.
  - **Fallback 1:** if no adapter is found, set `WGPU_BACKEND=dx12` and allow the fallback adapter in eframe's `WgpuConfiguration` when in screenshot mode.
  - **Fallback 2:** if a runner has no usable desktop, render the same `Shell` offscreen with `egui_kittest` 0.38 (`wgpu` and `snapshot` features). That is a new dev-dependency, needs a row in §2, and changes the evidence from "the window" to "the same UI rendered offscreen", so the Lead tells the user.
- **CI runs only if the user allows a push to `nedieanu-alex/forge` (Q3).** Without it, A1 and A2 stay unproven, and M0 can only show local evidence. Note: on a private repo, macOS minutes count ×10 against the Actions quota.
- **deny.toml**
  - `[licenses] allow = [MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, MPL-2.0, Unicode-3.0, BSL-1.0, CC0-1.0]`, `confidence-threshold = 0.9`. Anything not listed fails, which includes GPL, LGPL and AGPL.
  - `exceptions` contains only `epaint_default_fonts`, allowing `OFL-1.1` and `LicenseRef-UFL-1.0` (bundled font data, not linked code). Each exception has a comment.
  - `[bans] multiple-versions = "warn"`, `wildcards = "deny"`. `[sources] unknown-registry = "deny"`, `unknown-git = "deny"`. `[advisories]` uses the default DB with `yanked = "deny"`.
  - The final allow list is whatever the first `cargo deny check licenses` needs from that set. Any licence **outside** it goes to the user rather than being added quietly.

## 7. Proof that nothing was written to C: (`scripts/c-watch.ps1`, `scripts/c-watch.sh`)

- `c-watch.ps1 snapshot <label>` writes `G:\Forge\.tmp\c-watch\<label>.tsv`. Each row is root · relative path · kind · size · LastWriteTimeUtc, with no hashing. It covers:
  - the top level of `%LocalAppData%`, `%AppData%`, `%UserProfile%` and `%ProgramData%`;
  - depth 2 of the hot spots `%UserProfile%\.cargo`, `%UserProfile%\.rustup` (the stray leftovers), `%LocalAppData%\Temp`, `%LocalAppData%\D3DSCache`, `%LocalAppData%\NVIDIA` and `G:\rust` (the other Rust install must stay untouched);
  - the `HKCU\Environment` values (proves `--no-modify-path`).
- `c-watch.ps1 diff <a> <b>` reports NEW, REMOVED and CHANGED (mtime) rows. It writes `...\diff-<a>-<b>.txt` and exits 1 if any NEW or CHANGED row doesn't match `scripts/c-watch-noise.txt`. That file lists glob patterns, each with a reason and an owner, for example `%UserProfile%\.claude*`, `%LocalAppData%\Temp\claude\*` and `%AppData%\Claude` ("Claude Code itself") and Windows' own files (`%LocalAppData%\Microsoft\*` mtime, `IconCache.db`, `NTUSER.DAT*`).
- **Separating noise from Forge's own writes uses a control window.** Every snapshot is taken **after** Claude Code restarts with settings.json active (so TEMP points to G:):
  - `S0`, then about 10 minutes of normal Lead activity with no installs, then `S1`. `diff(S0,S1)` is the ambient noise; it is reviewed and added to the noise file with reasons.
  - `S1` is taken right before `rustup-init`. Then the install steps (§2 #1–#7) run, then `S2`.
  - Slices are built, tested and run (`forge --data-dir .tmp\forge-data --screenshot …`), then `S3`.
  - The milestone ends with `S4`.
  - The reported diffs are `S1→S2` (installs), `S2→S3` (build and run) and `S1→S4` (total).
  - If a CHANGED row in a hot spot can't be explained, the Lead stops and asks before going on.
- `c-watch.sh` is the macOS twin. It covers `~/Library` (top level plus `Caches`, `Application Support`, `Preferences` at depth 1), `~/.cache`, `~/.config`, `~/.local` and `~`. CI uses it only around the app-run step, since CI builds legitimately write `~/.cargo`.
- Known limit: a GPU driver may write its shader cache (`%LocalAppData%\D3DSCache`, `NVIDIA\DXCache`) the first time any wgpu app runs. Forge can't relocate that cache, so it is Q6.

## 8. Toolchain resolution: how `cargo` resolves to G:\Forge

The problem is that PATH lists `G:\rust\cargo\bin` first, so `cargo` would be the old install's proxy.
**Chosen fix: `.claude/settings.local.json` (git-ignored, machine-specific) with `env.PATH` = `G:\Forge\.toolchain\cargo\bin;` followed by the user's current PATH, copied literally.** With the existing settings.json env (`CARGO_HOME`, `RUSTUP_HOME`, `TEMP`, `TMP`, `CARGO_TARGET_DIR`), every Lead and subagent shell, both PowerShell and Git Bash, resolves `cargo`, `rustup` and `cargo-nextest` to `G:\Forge` with no per-command prefix that someone could forget. The user's global PATH and the registry are not touched. Why not the alternatives:
- Explicit full paths are verbose and error-prone across 6+ briefs.
- A dot-sourced `env.ps1` is forgotten in fresh subagent shells and doesn't cover Git Bash.
- Relying on the old proxy reading `RUSTUP_HOME` would leave a dependency on `G:\rust`.

Changing Claude Code config needs the user's yes (Q5). It takes effect after a restart.
- `scripts/check-toolchain.ps1` asserts that `(Get-Command cargo).Source`, `rustup show home`, `$env:CARGO_HOME` and `$env:TEMP` are under `G:\Forge`, and prints the versions. It runs first in every brief, and a slice fails fast on any mismatch.
- **Before the restart** (installing only): the Lead runs `G:\Forge\.tools\downloads\rustup-init.exe` with `$env:CARGO_HOME`, `RUSTUP_HOME`, `TEMP` and `TMP` set inline in the same PowerShell command, then calls `G:\Forge\.toolchain\cargo\bin\rustup.exe` by full path. Recommended order: restart first, then install.
- **Worktrees:** each slice sets `CARGO_TARGET_DIR=<its worktree>\target` so parallel builds don't fight over `G:\Forge\target`'s lock. The Lead checks that Claude Code puts worktrees inside `G:\Forge` (for example `.claude\worktrees\`) before starting slice B. If they land anywhere else, it stops.

## 9. Slices and order

```
P0 (Lead) git init, first commit of the docs as they are · user restarts Claude Code with settings.local.json
P1 (ci-release, on main, no Rust)  scripts/c-watch.ps1, c-watch.sh, c-watch-noise.txt, check-toolchain.ps1
P2 (Lead) S0 → control → S1 → install §2 #1–#6 → toolchain.txt → S2
A  (rust-implementer)  workspace skeleton                                   ── must merge before B, C, D
B  (rust-implementer) ║ C (ui-builder) ║ D (ci-release)   in parallel worktrees
T  test-engineer → R reviewer → G local-first-guard (runs S3/S4 diffs) → fixes → merge → K docs-keeper
```

| Slice | Owner | Owns exclusively | Depends on | Acceptance and commands |
|---|---|---|---|---|
| **P1** scripts | ci-release | `scripts/c-watch.ps1`, `scripts/c-watch.sh`, `scripts/c-watch-noise.txt`, `scripts/check-toolchain.ps1` | P0 | `c-watch.ps1 snapshot t1; … snapshot t2; … diff t1 t2` runs in under 30 s and writes only under `G:\Forge\.tmp\c-watch`. A PSScriptAnalyzer-free review by the Lead (no extra download). |
| **A** skeleton | rust-implementer | root `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `.gitattributes`, `.gitignore`, `.config/nextest.toml`, `crates/*/Cargo.toml`, every `crates/*/src/lib.rs` shell, plus **stubs with the final signatures** for `forge-paths/src/lib.rs`, `forge-app/src/{main,cli,logging,screenshot}.rs` and `forge-ui/src/{lib,theme,shell,title_bar}.rs` | P2 | `cargo metadata` shows 18 packages. fmt, clippy `-D warnings` and `cargo build --workspace` are green, and `cargo run -p forge-app -- --help` works. |
| **B** paths and logging | rust-implementer | `crates/forge-paths/src/**`, `crates/forge-paths/tests/**`, `crates/forge-app/src/{cli,logging}.rs`, `crates/forge-app/tests/**` | A | Tests: `data_dir_creates_missing_folder`, `data_dir_rejects_file_path`, `relative_data_dir_becomes_absolute`, `logs_dir_is_inside_root`, `file_log_lands_in_data_dir_logs`, `no_data_dir_means_no_files`, `cli_parses_all_flags`. Temp folders use `env!("CARGO_TARGET_TMPDIR")`, so no tempfile crate is needed and nothing goes to the OS temp. Run `cargo nextest run -p forge-paths -p forge-app`. |
| **C** window and title bar | ui-builder | `crates/forge-ui/src/**`, `crates/forge-ui/assets/**`, `crates/forge-ui/tests/**`, `crates/forge-app/src/{main,screenshot}.rs`, `docs/screens/m0-windows.png` | A (B's signatures come from A's stubs) | Tests: `forge_dark_matches_design_md` (parses the DESIGN.md colour table with `include_str!` and compares every hex), `no_hardcoded_colours_outside_theme` (scans `forge-ui/src` and `forge-app/src`), `title_bar_is_40px_with_three_apps` (headless `egui::Context::run`, no GPU), `logo_svg_loads`, `window_icon_png_decodes`. Run `cargo run -p forge-app -- --data-dir .tmp\forge-data --screenshot docs\screens\m0-windows.png`; the screenshot sits next to the canvas. |
| **D** CI and deny | ci-release | `.github/workflows/ci.yml`, `deny.toml` | A (P1 for the c-watch step) | `cargo deny check` is green locally. The workflow is checked by reading it (no `act`, no download). Actions are pinned by SHA. It is pushed only after Q3. |
| **T** tests | test-engineer | new tests only, under `crates/*/tests/` | B and C merged | Edge cases: a data dir on a read-only path gives an error rather than a panic; the screenshot watchdog fires. Run `cargo nextest run --workspace`. |
| **R** review | reviewer | — | T | The full diff against §1 and the hard rules (unwrap, hard-coded colours, C: paths, copied code). Runs fmt, clippy and nextest itself. |
| **G** guard | local-first-guard | — | R clean | Greps for path, network and telemetry problems. Runs the S3 and S4 c-watch diffs and saves them in `docs/evidence/M0/`. |
| **K** docs | docs-keeper | `docs/ROADMAP.md` (ticks M0), `docs/CHANGELOG.md`, `docs/DECISIONS.md` (D17 toolchain pin, D18 wgpu, D19 no-data-dir behaviour, D20 PATH via settings.local.json, D21 fonts timing, D22 native decorations for now) | G and CI green | Every tick links to evidence. |

## 10. Risks (one line each)

- eframe/egui 0.38.0 is one day old. If a blocking bug shows up, drop to 0.37.0 (same MSRV 1.95) and record it in DECISIONS.
- The Windows CI runner may not have a WARP adapter or an interactive desktop. Mitigations are the fallbacks in §6, with the change of evidence reported to the user.
- Running any GPU app can make driver shader caches appear on C: (Q6). c-watch's hot spots catch it.
- The same `G:\Forge\target` across worktrees would serialise builds and swap `forge.exe` between slices, so §8 gives each worktree its own target dir. Cost: about 3–5 GB of disk each.
- The wgpu dependency tree makes the first build slow (about 5–10 min) and may need licence exceptions. Any exception outside the §6 set goes to the user.
- CRLF checkouts on windows-latest can break `fmt --check`, which `.gitattributes eol=lf` prevents.
- SVG files carry large C2PA `<metadata>` blocks that usvg ignores. `logo_svg_loads` guards this.
- `include_bytes!("../../../design/logo/…")` ties the crates to the repo layout, which is acceptable because nothing is published (`publish = false`).

## 11. Rejected alternatives (one line each)

- `glow` renderer: Windows runners without a GPU only offer GL 1.1.
- Pre-rasterised PNG logo in the title bar: blurry at 125–200 % DPI.
- Drawing the logo with epaint Béziers: it duplicates the asset by hand.
- `cargo install --locked` for nextest and deny: 5–10 min of compiling and about 150 MB of extra crates. nextest's own docs prefer prebuilt binaries.
- `channel = "stable"`: CI and local can drift on the day a release lands, and there is no fixed MSRV.
- A placeholder test in every shell crate: noise with no value.
- winresource or embed-resource now: exe resources belong to M14 packaging.
- eframe `persistence`: writes to the OS config dir, which is C:.
- Frameless custom chrome in M0: snap layouts, resizing and macOS traffic lights are their own work (M3).
- Sysinternals Procmon for C: attribution: an extra download. The control-window diff is enough.
- An AppData fallback when `--data-dir` is missing: forbidden by LOCAL-FIRST.

## 12. Open questions for the user

1. **Toolchain:** pin `1.100.1` (recommended; reproducible MSRV, bumped deliberately) or keep `stable`?
2. **Fonts:** embed Inter, JetBrains Mono and Geist now (≈45 MB of downloads, keeping ≈1.5 MB of TTFs) or in M3 when visual match becomes a criterion (recommended)?
3. **CI push:** may we push to `nedieanu-alex/forge`? A1 and A2 need it. Private-repo macOS minutes count ×10. Nothing is pushed or tagged until you say so.
4. **No `--data-dir`:** stderr only with no files (recommended), or refuse to start?
5. **PATH:** may the Lead create the git-ignored `.claude/settings.local.json` with a PATH that puts `G:\Forge\.toolchain\cargo\bin` first, and will you restart Claude Code before the install?
6. **GPU shader caches:** if the driver writes `%LocalAppData%\D3DSCache` or `NVIDIA\DXCache` when Forge runs, should that go into LOCAL-FIRST's "may still touch C:" list (it is unavoidable for GPU apps), or is it a blocker?
7. **Title bar chrome in M0:** keep the native OS title bar above our 40 px bar (recommended), or go frameless now?
8. **Title-bar logo:** DESIGN.md says mono, while the canvas shows the small two-spark shape in flat ember. Use `forge-logo-small.svg` (recommended, closest to the canvas), mono tinted ember, or a new flat-ember small file?
9. **G:\rust and the C: leftovers** (`%UserProfile%\.cargo`, `.rustup`): leave them untouched (default). They are listed in the c-watch noise file as pre-existing. We never delete them without your word.
10. **Licence** for `[workspace.package] license`: proprietary for now, or a specific licence?

Sources checked 2026-12-02: crates.io API (eframe, egui_extras and egui_kittest 0.38.0, cargo-nextest 0.9.152, cargo-deny 0.22.2, tracing 0.1.44, tracing-subscriber 0.3.23, tracing-appender 0.2.5, clap 4.6.10, thiserror 2.0.21, image 0.25.10), docs.rs eframe 0.38.0 feature list (default = wgpu, accesskit, system_fonts…; persistence off), GitHub releases API (checkout v7.0.1, upload-artifact v7.0.2, rust-cache v2.9.3, install-action v2.90.12), nexte.st pre-built binaries page, egui `.github/workflows/rust.yml`.
