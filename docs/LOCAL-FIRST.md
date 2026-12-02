# Local-first and the C: drive rule

This is set in stone. The user has spent too long hunting down things that apps and AIs silently installed on C:. Forge must never do that.

## 1. While building Forge (this repo)

Everything the build needs lives inside `G:\Forge`:

| What | Where |
|---|---|
| Rust toolchain (rustup + cargo) | `G:\Forge\.toolchain\rustup`, `G:\Forge\.toolchain\cargo` |
| Cargo registry, git deps, build cache | inside `.toolchain\cargo` and `target\` |
| Temp files | `G:\Forge\.tmp` |
| Downloaded tools (Chrome for Testing, CodeGraph, ripgrep, REA…) for tests | `G:\Forge\.tools` |
| Node/npm (only if a dev tool truly needs it) | `G:\Forge\.tools\node`, npm cache in `.tools\npm-cache` |

`.claude/settings.json` sets these environment variables for every command Claude Code runs: `CARGO_HOME`, `RUSTUP_HOME`, `TEMP`, `TMP`, `npm_config_cache`, `npm_config_prefix`, `PIP_CACHE_DIR`, `PLAYWRIGHT_BROWSERS_PATH`. Claude Code does not override variables the PC already sets, so `scripts/forge-env.ps1` (PowerShell) and `scripts/forge-env.sh` (Git Bash) are how the env is actually set: dot-source one before any cargo or rustup command. Milestone M0 installs Rust there with `rustup-init --no-modify-path` (it must not edit the user's PATH or profile).

**Known exception that needs the user's yes:** on Windows, Rust's MSVC target needs the *Visual Studio Build Tools* (the C++ linker). If `link.exe` is not found, stop and ask the user. Offer: (a) install Build Tools where they choose (the installer lets you pick the location; some shared parts still go to C:), or (b) if they already have Visual Studio, use it. Never install it silently.

## 2. Forge the app, on a user's PC

### First run
- The installer asks for the install folder (Velopack `Setup.exe --installto <dir>`, or the MSI's folder picker). Default suggestion is a folder on the same drive as the user's projects, not `%LocalAppData%`.
- On first launch Forge asks for its **data folder** (settings, database, logs, caches, Vault) with the native folder picker. The choice is kept in `forge-data-dir.txt` next to the exe, the one file Forge writes outside the data folder and projects. A folder on C: gets one "are you sure?" box, remembered in that file. `--data-dir` overrides the pointer and writes nothing.

### Per project
Each project gets a git-ignored `.forge/` folder:
```
.forge/
  tools/        project-local CLIs and toolchains
  cache/        npm, pip, cargo, gradle caches
  tmp/          TEMP for agents in this project
  browser/      agent-browser profiles (per project)
  android/      AVD images and SDK pieces if the project uses them
  index/        code index (CodeGraph keeps .codegraph/ at the root)
```

### The fence around every agent process
When Forge starts an engine (Claude Code, Codex…) or any tool for a project, it sets the child's environment so "home" folders point into the project:
`CARGO_HOME`, `RUSTUP_HOME`, `npm_config_cache`, `npm_config_prefix`, `PIP_CACHE_DIR`, `PIPX_HOME`, `UV_CACHE_DIR`, `GRADLE_USER_HOME`, `ANDROID_SDK_ROOT`, `ANDROID_AVD_HOME`, `PLAYWRIGHT_BROWSERS_PATH`, `TEMP`, `TMP`, `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME` (macOS/Linux), plus the engine-specific config-dir variables where the CLI supports one. If the parent already sets `CARGO_HOME`, `RUSTUP_HOME`, `ANDROID_SDK_ROOT` or `ANDROID_AVD_HOME`, the fence keeps that value (D40). This lives in one place: `crates/forge-paths` → `ProcessFence`.

### Shared tools
Anything used beyond one project (Node, Git, Ghidra, apktool, Android SDK, Chrome for Testing) is installed only after Forge asks "Install where?" and shows the default it suggests. Settings › Tools lists them.

### Install map
A table of everything Forge or its agents installed: name, version, path, size, installed by (user/agent/session), date, with **Move** and **Remove** buttons. Every install path goes through `forge-paths::InstallMap::record` — no exceptions.

### C: watch (Windows) / home watch (macOS)
After each agent turn Forge scans the usual system locations (`%AppData%`, `%LocalAppData%`, `%UserProfile%` top level, `%ProgramData%`; on macOS `~/Library`, `~/.cache`, `~/.config`, `~/.local`) for entries created during the turn and shows them with a **Move into project** action. It is cheap: compare directory listings and mtimes, never hash.

### What may still touch C: (tell the user, list in the Install map)
- Windows' own uninstall entry and Start-menu shortcut.
- The system web view runtime (WebView2) if it isn't already present — ask first.
- An engine CLI's own sign-in folder if that CLI offers no way to move it.
- GPU driver shader caches written when a wgpu app runs, e.g. `%LocalAppData%\NVIDIA\DXCache` (seen on the dev PC) and `%LocalAppData%\D3DSCache`; Forge cannot move them. Listed in `scripts/c-watch-noise.txt` (see DECISIONS D25).

## 3. Network
- No telemetry, ever. Tools Forge starts get their telemetry switched off (e.g. `CODEGRAPH_TELEMETRY=0`).
- Update check only when the user enabled "Check for updates".
- Downloads only from Settings or when the user asks the agent; each shows source, size and destination first.
- Remote access is off by default (see `docs/PRODUCT.md` › Remote access).
