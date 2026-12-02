# Feature Specification: M3 Agentic mode UI

**Feature**: `001-m3-agentic-mode-ui`
**Status**: Draft
**Input**: Forge's Agentic mode screen (design/canvases/Main.dc.html): start and interrupt engine turns through the daemon, stream EngineEvents into the hub, sessions sidebar, virtualized transcript with grouped tool calls, plan cards, checkpoints and rewind, the composer with Build/Plan/Ask enforced per engine, Ask mode with cost footer, and a single merged frameless title bar.

Design and build order: `docs/plans/M3-agentic.md`. Tokens: `DESIGN.md`, `design/tokens.css`. This spec states behaviour only.

## User Scenarios & Testing

### User Story 1 - Ask an agent to change my project (Priority: P1)

The user opens a project folder, starts a new session, types a request and presses Enter. The chosen engine (an installed CLI) works on it. The user watches the answer, tool calls and edits appear live, and can stop the turn at any time.

**Why this priority**: it is the product's core loop; everything else (heads, planner, IDE) builds on it.

**Independent Test**: with a fake engine, open a project, send a prompt, see the streamed transcript, press Stop on a second prompt and see it end once.

**Acceptance Scenarios**:

1. **Given** a project is open and an engine is detected, **When** the user sends a prompt in Build mode, **Then** the transcript streams text and grouped tool calls and the session shows "Running" in the sidebar until the turn ends.
2. **Given** a turn is running, **When** the user presses Stop, **Then** the turn ends as interrupted, no engine process is left, and the composer returns to Send.
3. **Given** the window is closed during a turn, **When** the user reopens Forge, **Then** the session shows the turn's output so far and, if it finished, its result.

### User Story 2 - Plan or ask without changing files (Priority: P1)

The user picks Plan or Ask in the composer. The agent cannot write files in either. Plan answers with a plan card the user can approve. Ask answers cheaply and shows what it cost.

**Why this priority**: read-only modes are a safety promise, not a convenience.

**Independent Test**: per engine, launch a Plan and an Ask turn and check the read-only flags; live, ask the engine to create a file and check none appears.

**Acceptance Scenarios**:

1. **Given** Plan mode, **When** the engine answers with a numbered list, **Then** a plan card with Approve appears; Approve starts a Build turn that references the plan.
2. **Given** Ask mode, **When** the answer ends, **Then** a footer shows model, tokens and cost (or "cost not reported by <engine>").
3. **Given** Plan or Ask mode, **When** the engine is told to write a file, **Then** no file is written.

### User Story 3 - Go back to an earlier state (Priority: P2)

After each turn Forge keeps a checkpoint of the project files. The user can rewind to one and undo that rewind.

**Why this priority**: it is what makes letting an agent edit safe.

**Independent Test**: edit files over three turns, rewind to checkpoint 1, compare files; then undo via the snapshot taken before the rewind.

**Acceptance Scenarios**:

1. **Given** three finished turns, **When** the user confirms Rewind on checkpoint 1, **Then** files match that checkpoint, files added later are gone, and the user's branch, index and HEAD are unchanged.
2. **Given** a turn is running, **When** the user looks for Rewind, **Then** it is disabled.

### User Story 4 - Pick up an earlier session (Priority: P2)

The sidebar lists this project's sessions (Active, Earlier) with a filter. Selecting one shows its transcript; sending a prompt resumes the engine's own conversation.

**Why this priority**: long work spans days.

**Independent Test**: end a turn, restart daemon and UI, select the session, send a prompt and see the engine receive the stored resume token.

**Acceptance Scenarios**:

1. **Given** sessions exist, **When** the user types in the filter, **Then** only matching titles remain.
2. **Given** an earlier session, **When** the user sends a prompt, **Then** the same engine resumes its conversation.

### User Story 5 - One window bar (Priority: P2)

The title bar and window controls are one bar. It drags, snaps, resizes, minimizes, maximizes and closes like a native window on Windows and macOS.

**Why this priority**: approved in the canvas; the user asked for it.

**Independent Test**: pure hit-region tests plus one announced manual run on each OS.

**Acceptance Scenarios**:

1. **Given** the window, **When** the user drags the bar or double-clicks it, **Then** it moves, or maximizes and restores.
2. **Given** a maximized window, **When** the pointer is at the edge, **Then** no resize border is offered.

### Edge Cases

- No project open, no sessions, empty transcript, no heads, no engine installed: each shows an empty state (plan §6).
- The folder is not a git repository: checkpoints are off, with a visible note; Forge never runs `git init`.
- An engine is missing or exits with an error, hits the idle limit or the time ceiling: the turn ends once, with a notice; the session stays usable.
- A second prompt is sent while a turn runs: Send is Stop, so it is refused (daemon also refuses).
- The user switches engine mid-session: the new engine starts fresh and the transcript says so.
- After a rewind the engine still remembers later turns: Forge adds a one-line note to the next prompt.
- A model or effort value starting with `-` or containing control characters is rejected at the daemon edge.
- Very long sessions (10,000 messages) scroll without lag; streaming text does not re-lay-out old messages.
- The daemon from an older Forge build is still running: the app stops and restarts it.
- Cursor Agent is not installed here: its mode flags are covered by launch tests only, not by a live run.

## Requirements

### Functional Requirements

- **FR-001**: The system MUST start, stream and interrupt a turn through the daemon, so turns survive closing the window, and the daemon MUST NOT exit idle while a turn runs.
- **FR-002**: The system MUST map Build, Plan and Ask to read-only or write-capable launches per engine; Plan and Ask MUST never launch with write access. Ask MUST use a cheap model by default.
- **FR-003**: The system MUST store sessions, turns, resume tokens and checkpoints, and MUST resume an engine's conversation after a restart.
- **FR-004**: The system MUST snapshot project files after each turn as hidden git refs without changing the user's branch, index or HEAD, and MUST offer rewind that can itself be undone.
- **FR-005**: The transcript MUST group consecutive tool calls into one line, render Markdown and highlighted code, show plan cards and checkpoint rows, and stay at 60 fps at 10,000 messages.
- **FR-006**: The composer, sessions sidebar, Heads panel (empty), status bar and the single title bar MUST match `design/canvases/Main.dc.html`, using only the theme tokens.
- **FR-007**: The system MUST NOT invent data: unknown cost, context size or index state is shown as unknown or left out.
- **FR-008**: The system MUST validate model, effort and attachment paths at the IPC edge, and MUST NOT open a console window or write outside the working folder.

### Key Entities

- **Session**: one conversation in one project: title, engine/model/effort/mode settings, status (Idle, Running, Plan waiting), last activity.
- **Turn**: one prompt and the engine's reply: mode, engine, model, outcome, token usage, resume token, checkpoint.
- **Checkpoint**: a snapshot of project files after a turn, numbered per session; kept as a hidden git ref.
- **Transcript block**: what the screen shows, folded from the event log: user message, answer, thinking, tool group, plan card, notice, checkpoint row, Ask footer.
- **Plan card**: a Plan-mode answer split into steps, with Approve.

## Success Criteria

- **SC-001**: A user opens a folder and sees the first streamed words of a reply within one second of the engine producing them (fake-engine test measures hub-to-screen latency).
- **SC-002**: The transcript with 10,000 messages renders at p99 ≤ 16 ms per frame headlessly (CPU layout and tessellation).
- **SC-003**: For all four engines, Plan and Ask launch read-only (tests); live Ask cannot write a file on the engines installed here.
- **SC-004**: Rewind restores files exactly and leaves branch, index and HEAD untouched (tests).
- **SC-005**: The screenshot of the sample session matches the canvas and the user signs it off.

## Assumptions

- Unknown prices and context windows are left empty rather than guessed.
- Approving a plan runs a Build turn in the same session; per-step progress comes with Hydra (M4).
- Single-engine variants stand in for the Hydra chips and rows until M4; the list is in plan §6 and needs the user's OK before the UI slices.
- Product questions awaiting the user (plan §11): non-git projects get no checkpoints; rewind restores files only; Ask model defaults (Claude `haiku`, others the engine default).
- Windows 11 snap-layout flyout over the maximize button is not part of M3.
