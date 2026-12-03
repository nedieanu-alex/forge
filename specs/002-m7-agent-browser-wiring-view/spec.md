# Feature Specification: M7 agent browser wiring and view

**Feature**: `002-m7-agent-browser-wiring-view`
**Status**: Built (awaiting user sign-off). S3, S4, S5 and the independent review fixes are on `main`; evidence in `docs/ROADMAP.md` (M7 block) and `docs/evidence/M7/`.

**Deltas from this spec as built**:
- `PROTOCOL_VERSION` is 9, not one bump: 8 for the browser request/reply/push families and `McpScope` browser access, 9 because S4 added user `BrowserRequest::Navigate` and `SetDevice` (D127).
- FR-002's tool list: browser tools are listed whenever the feature is on, installed or not (D126); `browser_sign_in` is the only one hidden (while `NoSignIns`).
- The per-project persisted `browser.tools` setting is **not implemented**; only the runtime `BrowserAdmin::SetEnabled` exists.
- The Elements and Recording panes are placeholders; recording was cut as planned.
- `BrowserInput::Text` is now `Text{text}` (it could not serialize as a tagged newtype).
- SC-002 (screenshot matches the canvas) and the items the canvas does not show remain pending the user's sign-off. Input-to-frame latency and preset-switch time are not measured on real Chrome.
**Input**: Wire the M7 BrowserService into the daemon, IPC, Forge MCP browser tools and the `forge browser` CLI (S3), and build the Browser view in egui to Browser.dc.html with its own BrowserPort link (S4), per docs/plans/M7-browser.md.

Source of truth for the design: `docs/plans/M7-browser.md` §4–§8 and `design/canvases/Browser.dc.html`. S1 (domain, installer, CDP seam) and S2 (`BrowserService`) are on `main`.

## User Scenarios & Testing

### User Story 1 - The agent drives a browser through Forge's MCP tools (Priority: P1)

A Build turn (or a Hydra head) gets `browser_*` tools from Forge's MCP server. It navigates, snapshots, clicks and asserts on a page; each call settles by itself and is recorded as a step.

**Why this priority**: without the wiring, the S2 service is unreachable; this is the milestone's core.

**Independent Test**: `browser_e2e_navigate_click_assert_over_mcp` (real daemon + `forge mcp-serve` + `FakeCdp`).

**Acceptance Scenarios**:

1. **Given** a Build turn, **When** the engine lists tools, **Then** it sees the full browser set; a Plan/Ask turn sees only the read-only subset (no click/type/press_key/sign_in).
2. **Given** Chrome for Testing is not installed, **When** the agent calls a browser tool, **Then** the error tells it to ask the user where to install and how (`forge browser install --dest <dir>` or the panel's Install).
3. **Given** a session's cap, **When** it calls a tool, **Then** the tab is that session's own; no parameter can name another tab.

### User Story 2 - The user watches and takes over in the Browser view (Priority: P1)

The globe button opens the Browser view, built to `Browser.dc.html`: address row, tab strip, LIVE badge, Pause / Take over / Stop, the live page, Console/Network/Elements/Recording, and the right panel with steps and the steer box.

**Independent Test**: forge-ui unit tests listed in plan §7 S4 and the `FakeBrowserPort` screenshot `docs/screens/m7-browser.png`.

**Acceptance Scenarios**:

1. **Given** an agent tab, **When** the user presses Take over, **Then** input is forwarded and the agent's next call waits; Hand back returns control.
2. **Given** the panel is closed, **Then** no frames flow and nothing repaints.
3. **Given** Chrome is not installed, **Then** the view shows the install empty state and dialog (folder picker, C: confirm).

### Edge Cases

- Paused/User control: an agent call waits up to 45 s, then returns `paused`. Stopped: "stopped by the user, do not retry, ask them".
- Frames, console and network lines are ephemeral pushes and never reach the hub store; steps and tab/control events replay to a late client.
- Blocked URL (`file:`, `chrome:` …) shows a notice; downloads are denied.

## Requirements

### Functional Requirements

- **FR-001**: The daemon MUST host one `BrowserService` and expose it over IPC (`Request::Browser`, `ServerMsg::Browser`), bumping `PROTOCOL_VERSION`.
- **FR-002**: Browser tool lists and `allowedTools` MUST come from `BrowserAccess` via `McpScope`, never hand-listed.
- **FR-003**: The agent session MUST come from the MCP cap, not tool params.
- **FR-004**: `forge browser status|install --dest <dir>` MUST exist with no default destination; there is no MCP install tool.
- **FR-005**: The UI MUST use its own `BrowserPort` and link thread (`forge-app/src/browser_link.rs`), decode JPEG off the UI thread, keep only the newest frame, and use only theme tokens.
- **FR-006**: Screenshot results MUST carry an MCP image block and the file path.

### Key Entities

- **BrowserView / BrowserStep / Control / DevicePreset**: shared types in `forge-core::browser` (S1).
- **McpScope**: per-turn tool scope (heads, index, browser access).

## Success Criteria

- **SC-001**: All S3 and S4 test names in plan §7 pass; fmt and workspace clippy clean.
- **SC-002**: The Browser view screenshot matches `Browser.dc.html` (user sign-off pending).

## Assumptions

- Open questions answered with the plan's recommendations: Stop does not interrupt the turn; My tabs share the project profile, agents get disposable contexts.
- Sign-ins are a seam only (`NoSignIns`) until the Vault milestone.
- No `.specify/memory/constitution.md` exists in this repo; `CLAUDE.md` and `docs/` are the governing rules.
