# Local-first and the C: drive rule

This is set in stone. The user has spent too long hunting down things that apps and AIs silently installed on C:. Forge must never do that with tools, caches, agent clutter or anything that grows without bound; Forge's own small, capped per-user state is the only default exception listed below.

## 1. While building Forge (this repo)

Everything the build needs lives inside `G:\Forge`:

| What | Where |
|---|---|
| Rust toolchain (rustup + cargo) | `G:\Forge\.toolchain\rustup`, `G:\Forge\.toolchain\cargo` |
| Cargo registry, git deps, build cache | inside `.toolchain\cargo` and `target\` |
| Temp files | `G:\Forge\.tmp` |
| Downloaded tools (CodeGraph, ripgrep, REA…) for tests | `G:\Forge\.tools` |
| Node/npm (only if a dev tool truly needs it) | `G:\Forge\.tools\node`, npm cache in `.tools\npm-cache` |

`.claude/settings.json` sets these environment variables for every command Claude Code runs: `CARGO_HOME`, `RUSTUP_HOME`, `TEMP`, `TMP`, `npm_config_cache`, `npm_config_prefix`, `PIP_CACHE_DIR`, `PLAYWRIGHT_BROWSERS_PATH`. Claude Code does not override variables the PC already sets, so `scripts/forge-env.ps1` (PowerShell) and `scripts/forge-env.sh` (Git Bash) are how the env is actually set: dot-source one before any cargo or rustup command. Milestone M0 installs Rust there with `rustup-init --no-modify-path` (it must not edit the user's PATH or profile).

**Known exception that needs the user's yes:** on Windows, Rust's MSVC target needs the *Visual Studio Build Tools* (the C++ linker). If `link.exe` is not found, stop and ask the user. Offer: (a) install Build Tools where they choose (the installer lets you pick the location; some shared parts still go to C:), or (b) if they already have Visual Studio, use it. Never install it silently.

## 2. Forge the app, on a user's PC

### First run
- The installer asks for the install folder (Velopack `Setup.exe --installto <dir>`, or the MSI's folder picker). Default suggestion is a folder on the same drive as the user's projects, not `%LocalAppData%`.
- `forge.exe` opens directly. There is no first-run data-folder picker. Its data folder defaults to `%LocalAppData%\Forge` on Windows and `~/Library/Application Support/Forge` on macOS. `--data-dir` overrides it for one run, and a `forge-data-dir.txt` pointer next to the exe overrides it for every run; neither writes anything for the default. An explicit pointer to a folder on C: still gets one "are you sure?" box, remembered in that file.
- The data folder is small state only: settings, the daemon pipe/token/lock, the SQLite store, logs, and the small agent files under `<data>/acp/` (D145): the kept ACP registry copy `registry.json`, one options file per agent in `options/`, and `scratch/`, the empty folder an agent's options probe runs in when no project is open. Logs roll by size (at most five files of 2 MiB for each process kind). Non-project process temp is the bounded, disposable `<data>/tmp`, emptied when the daemon starts. Caches, toolchains, downloads and browser profiles never default here.

### Per project
Each project gets a git-ignored `.forge/` folder:
```
.forge/
  tools/        project-local CLIs and toolchains
  cache/        npm, pip, cargo, gradle caches
  tmp/          TEMP for agents in this project
  browser/      WebView2 profiles (per project): profile\ for the user's tabs, agents\<session>\ per agent session, removed with the session (D153)
  android/      AVD images and SDK pieces if the project uses them
  index/        code index (CodeGraph keeps .codegraph/ at the root)
```

### The fence around every agent process
When Forge starts an engine (Claude Code, Codex…) or any tool for a project, it sets the child's environment so "home" folders point into the project:
`CARGO_HOME`, `RUSTUP_HOME`, `npm_config_cache`, `npm_config_prefix`, `PIP_CACHE_DIR`, `PIPX_HOME`, `UV_CACHE_DIR`, `GRADLE_USER_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_AVD_HOME`, `PLAYWRIGHT_BROWSERS_PATH`, `TEMP`, `TMP`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` (macOS/Linux), plus the engine-specific config-dir variables where the CLI supports one. If the parent already sets `CARGO_HOME`, `RUSTUP_HOME`, `ANDROID_SDK_ROOT` or `ANDROID_AVD_HOME`, the fence keeps that value (D40). This lives in one place: `crates/forge-paths` → `ProcessFence`.

### Shared tools
Anything used beyond one project (Node, Git, Ghidra, apktool, Android SDK) is installed only after Forge asks "Install where?" and shows the default it suggests. That suggestion is never under `%LocalAppData%` (or the macOS application-support data folder): on Windows Forge suggests a folder on the current project's drive when it knows one, and otherwise the user chooses. Settings › Tools lists them.

### Install map
A table of everything Forge or its agents installed: name, version, path, size, installed by (user/agent/session), date, with **Move** and **Remove** buttons. Every install path goes through `forge-paths::InstallMap::record` — no exceptions.

### C: watch (Windows) / home watch (macOS)
After each agent turn Forge scans the usual system locations (`%AppData%`, `%LocalAppData%`, `%UserProfile%` top level, `%ProgramData%`; on macOS `~/Library`, `~/.cache`, `~/.config`, `~/.local`) for entries created during the turn and shows them with a **Move into project** action. It is cheap: compare directory listings and mtimes, never hash.

### What may still touch C: (tell the user, list in the Install map)
- Forge's small default data folder (`%LocalAppData%\Forge`): settings, daemon IPC state, the SQLite store and capped logs only.
- Windows' own uninstall entry and Start-menu shortcut.
- The system web view runtime (WebView2) if it isn't already present — ask first.
- An engine CLI's own sign-in folder if that CLI offers no way to move it.
- GPU driver shader caches written when a wgpu app runs, e.g. `%LocalAppData%\NVIDIA\DXCache` (seen on the dev PC) and `%LocalAppData%\D3DSCache`; Forge cannot move them. Listed in `scripts/c-watch-noise.txt` (see DECISIONS D25).

## 3. Network
- No telemetry, ever. Tools Forge starts get their telemetry switched off (e.g. `CODEGRAPH_TELEMETRY=0`).
- Update check only when the user enabled "Check for updates".
- Model lists (models.dev) and the ACP agent registry (`https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`) are fetched over HTTPS only while **Update model lists** is on, each at most once a day; a failed fetch keeps the last copy, and with the switch off Forge uses the copy compiled into the app (D134, D145). Forge never runs an agent through npx or uvx.
- Downloads only from Settings or when the user asks the agent; each shows source, size and destination first.
- Remote access is off by default (see `docs/PRODUCT.md` › Remote access).

The agent browser uses the system web view (WebView2, part of Windows; WKWebView on macOS) inside the Forge window (D133). Forge downloads no browser; if WebView2 is missing the pane says so and links to Microsoft's page. WebView2 is started with SmartScreen URL checks turned off, so browsing in the pane sends no URLs to Microsoft's reputation service.
