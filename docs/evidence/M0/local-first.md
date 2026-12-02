# M0 local-first evidence (2026-12-02, Windows 11, branch m0)

Snapshots by `scripts/c-watch.ps1` (top level of %LocalAppData%, %AppData%, %UserProfile%, %ProgramData%; depth 2 of .cargo, .rustup, Temp, D3DSCache, NVIDIA, G:\rust; HKCU\Environment as len + sha256). Noise list: `scripts/c-watch-noise.txt`.

| Window | Diff | Result |
|---|---|---|
| S0 → S1, 10 min control, no installs | `c-watch-S0-S1-control.txt` | clean (Claude Code, NVIDIA shader cache, other apps' temp files) |
| S1 → S2, rustup-init, Rust 1.100.1, nextest, cargo-deny, fonts | `c-watch-S1-S2-installs.txt` | clean; HKCU\Environment\Path identical, so `--no-modify-path` held |
| S3pre → S3, Forge app runs only | `c-watch-S3pre-S3-app-runs.txt` | **clean: NEW 0, REMOVED 0, CHANGED 0** |
| S2 → S3, ~1 h of builds and agents | `c-watch-S2-S3-build-period.txt` | not clean; every row attributed below |
| S3 → S4, final checks (fmt, clippy, nextest, deny) | `c-watch-S3-S4-final-checks.txt` | clean apart from `%UserProfile%\.codex` (Codex app) |

## App runs (S3pre → S3)
- **Screenshot mode, debug:** exit 0, 1.75 s wall.
- **Screenshot mode, release:** exit 0, 1.51 s wall. The PNG is `docs/screens/m0-windows-release.png`.
- **Normal run, release, with `--data-dir`, 10 s:**
  - Network: 0 TCP connections and 0 UDP endpoints, at 5 s and at 10 s.
  - No child processes, so no conhost.
  - Idle CPU: 0 ms over 3 s.
  - Working set: 220 MB.
  - `CloseMainWindow` gave exit 0.
- **Normal run, release, without `--data-dir`, started with an empty working folder:** 0 files created in that folder, none in the exe folder, and nothing on C: (same snapshot window). Exit 0.
- **Data dir contents afterwards:** only `logs/forge.2026-12-02.log`.

## S2 → S3 attribution (none caused by forge.exe)
- **`G:\rust\cargo`, `.global-cache`, `G:\rust\rustup\{downloads,tmp,toolchains,update-hashes}`** (22:41–22:42): a Bash subagent's env script failed to load, so cargo fell back to the user's own G:\rust. The user said to leave it. The env rule is fixed (plan §0 Q5).
- **`%UserProfile%\.codex`, `.grok`, `.treeboss`, `%AppData%\TreeBoss`, `%LocalAppData%\Discord`, `Temp\.ses`, `Temp\DiagOutputDir\RdClientAutoTrace`:** other apps on this PC (Codex, Grok, TreeBoss, Discord, the Remote Desktop client), at times when Forge was not running.
- **`Temp\x`** (0 bytes, 23:04:30): most likely a Claude Code subagent's Git Bash `/tmp` (Git Bash maps `/tmp` to the real C: temp folder). New rule: agents never use `/tmp`; scratch goes under `G:\Forge\.tmp`.
- **`Temp\wctC39F.tmp`** (content dated 2026-11-30): a Windows component temp file, not created by Forge.

## Static checks (local-first-guard, reviewer)
- No path construction outside forge-paths.
- No AppData or home folder use.
- eframe persistence is off.
- No networking crates or code.
- No telemetry.
- No `Command::new`.
- `windows_subsystem = "windows"`: PE subsystem 2 is checked by `tests/gui_subsystem.rs`.
