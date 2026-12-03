# Forge M3 Agentic executable verification — run 2

## Result

**FAIL** — the primary Agentic flow ran, but the approved Codex Build did not append the requested text on a new line. The file became `hellobye` even though the plan and assistant response said the text was on its own line. Rewind restored the original file.

## Setup and build

- Synced with `main`; `git log -1` was `8a6196d` (or later).
- Built the release executable in the requested worktree-local cache with `. /g/Forge/scripts/forge-env.sh 'G:\Forge\target\wt-m3retest' && cargo build --release -p forge-app`.
- Build completed with exit code 0. Final output: `Finished release profile [optimized] target(s) in 39.70s`.
- Fixture project: `G:\Forge\.tmp\m3exe2\proj`; initial commit `4e42bb2 Initial fixture`; initial branch `master`.
- Launched Forge twice using `--data-dir G:\Forge\.tmp\m3exe2\data`. Both launches stayed within the three-launch limit.
- No tests were run; verification used the actual Windows app as requested.

## Step results

| # | Result | Evidence |
|---|---|---|
| 1. Window chrome and controls | **PARTIAL** | `04-maximized.png`, `06-restart.png`. Forge showed one integrated 40 px toolbar with no OS title bar above it. Double-clicking the bar maximized and restored; minimize and the app close control worked. Dragging the window, edge resizing, and minimum size were not conclusively verified. |
| 2. Open project, new session, engines and effort | **PASS** | `01-empty.png`, `02-ask.png`. Opened `proj`; created a session. Engine picker listed Claude, Codex, and OpenCode, with Cursor marked “Not installed”; the effort picker exposed low/medium/high/xhigh/max. |
| 3. Rename, filter, delete | **PASS** | Rename to `M3 verified` committed on Enter without freezing. Filtering by `verified` showed the session. Deleting a throwaway session required confirmation and removed that session; the retained session and project files remained. The final screenshots do not show each transient menu. |
| 4. Ask and cost footer | **PASS** | `02-ask.png`. Claude Ask answered the one-sentence question and showed `Ask · claude · haiku · 6 in · 475 out · $0.2036`. `hello.txt` stayed unchanged. |
| 5. Plan approval and Codex Build | **FAIL** | `03-build-rewound.png`. Plan card was approved; Build showed `Ran 4 commands · 4 commands · 15.9 s` and a checkpoint. Immediately after Build, `Get-Content hello.txt -Raw` returned `hellobye` with no line break, contradicting the plan and the response “Added bye on its own line in hello.txt.” |
| 6. Stop a running Build | **PASS** | `06-restart.png`. Stop produced the red `Interrupted` state and the composer remained available. No Forge console window appeared during the turn. |
| 7. Rewind and preserve Git state | **PASS** | `03-build-rewound.png`; shell output below. Rewind to checkpoint 2 restored `hello.txt` to `hello`; branch remained `master`, index and worktree were clean, and the fixture commit was unchanged. |
| 8. Restart persistence | **PASS** | `06-restart.png`. After closing and relaunching with the same data directory, Forge reopened project `proj`, selected `M3 verified`, and restored the Ask, Plan, Build, rewind, and interrupted transcript with composer available. |
| 9. Narrow window (~960×630) | **PARTIAL** | No screenshot. The app worked at its default 1440×900 window. I could not set the exact narrow dimensions through desktop automation, so clipping and right-panel collapse at the requested size remain unverified. |
| 10. IDE switch | **PASS** | `05-ide.png`. IDE showed Explorer entries `.forge`, `hello.txt`, and `README.md`; a blank editor with an open-file prompt; Terminal/Problems/Tests/Output tabs; and the Agent transcript at right. M5 UI is visibly in progress; only the layout was checked. |
| 11. Visual comparison with sample canvas | **PASS** | Compared with `docs/screens/m3-agentic-sample.png` and `design/canvases/Main.dc.html`. See “Visual differences” below. |

## Defects reproduced

1. **Codex Build omitted the newline when appending the planned line.** Repro: create the fixture with `hello`, ask Codex to plan “Plan adding a line 'bye' to hello.txt; don't edit”, approve, then Build. The UI reports the line was added on its own line, but the file reads `hellobye`. Rewinding checkpoint 3 to checkpoint 2 restores `hello`.

No other defect was proven in this run. Window drag/edge resize/minimum size and narrow-width behavior remain unverified rather than reported as defects.

## Visual differences from the sample

- The sample has multiple Active/Earlier sessions, an “1 agent running” indicator, populated Heads cards, and a pending plan with an Approve button. The fixture run has one session, “Heads none,” no running-agent indicator, and the plan shown as “approved by you.”
- The high-level dark layout, integrated toolbar, session rail, central transcript/composer, and right-side Heads area match the sample’s arrangement. The IDE view changes the center to an editor area and adds the Explorer and bottom tool tabs.
- `05-ide.png` includes a thin desktop border around the maximized Forge window; the Forge UI itself is visible.

## Console and provider observations

- **Console window:** none observed during either launch or any agent turn. Forge remained a windowed app; the app’s Terminal panel is part of the Forge UI.
- **Provider limits:** no Claude or Codex limit was hit. The single Claude Ask completed, and Codex Plan/Build completed.
- **REA limits:** REA identified the executable as an x86-64 PE (SHA-256 `e0e9ba2cbff88f40a9b3ded464a268f7fcbfc7419873a5b0daf6973919703a41`). Static binary overview was unavailable because no supported Ghidra/IDA setup was configured and Hopper was unsupported for this Windows target. REA native UI capture was also unavailable because its native UI provider only supports macOS. These are tooling limits, not app failures. UI findings were recorded from the live Windows app and screenshots.

## Command evidence

- Build: `. /g/Forge/scripts/forge-env.sh 'G:\Forge\target\wt-m3retest' && cargo build --release -p forge-app` → exit 0; `Finished release profile [optimized] target(s) in 39.70s`.
- Post-rewind fixture checks: `git status --short --branch` → `## master`; branch → `master`; `git log -1 --oneline` → `4e42bb2 Initial fixture`; `Get-Content hello.txt -Raw` → `hello`; `git diff --cached --exit-code` and `git diff --exit-code` → no output (clean).
- Shutdown: clicked Forge’s own close button after the restart check, then ran `G:\Forge\target\wt-m3retest\release\forge.exe daemon --stop --data-dir G:\Forge\.tmp\m3exe2\data`. A follow-up process query returned `No forge process remains.`

## Screenshot index

- `01-empty.png` — empty Forge window before opening the fixture.
- `02-ask.png` — Ask response and cost footer.
- `03-build-rewound.png` — approved plan, grouped tool line, Build response, checkpoint and rewind notice.
- `04-maximized.png` — maximized window chrome.
- `05-ide.png` — IDE layout and file explorer.
- `06-restart.png` — restored project/session transcript and interrupted status after restart.

## REA evidence

Investigation `inv_682dd776c0` contains the saved executable identification/analysis limits, live-run notes, screenshots summary, and findings. Relevant evidence IDs: executable identification `e_6fe71a9a8b`; static analysis limits `e_29da4d98e2`; Windows-native capture provider limit `e_73385119c4`; transcript after restart `e_dd09384d45`; screenshot review `e_5315a1a45f`; Build output mismatch `e_e087f2fd8c` / note `e_a1096c51d4`.
