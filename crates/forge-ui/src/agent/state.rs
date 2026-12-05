//! UI-side agentic state: the port's events folded into what the panels draw. All logic
//! here is pure or trivially testable; egui never appears.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use forge_core::agent::{AgentEvent, AgentMode, SessionRow, SessionStatus, StartTurn, TurnId};
use forge_core::engine::TurnEnd;
use forge_core::ipc::EngineInfo;
use forge_core::{Event, Project, SessionId, Topic};

use crate::heads::diff_view::DiffViewState;
use crate::heads::model::{HeadsModel, head_display_name, role_verb};

use crate::agent::port::{PortConnection, PortEvent, PortOperation, PortOutcome};
use crate::transcript::{TranscriptModel, VirtualList};

/// Where one session's stored transcript is in its load lifecycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranscriptLoad {
    /// No load was requested since this UI process started.
    #[default]
    Unrequested,
    /// A load command is in flight; live events wait in order.
    Loading,
    /// Stored events and the live backlog have been folded.
    Loaded,
}

/// Per-session UI state that survives switching sessions.
pub struct SessionUi {
    pub model: TranscriptModel,
    pub list: VirtualList,
    pub transcript_load: TranscriptLoad,
    /// Highest session-topic event seq folded into this UI state.
    pub transcript_seq: u64,
    /// Live events waiting for the stored transcript load, keyed by seq.
    pub transcript_backlog: BTreeMap<u64, Event>,
    pub draft: String,
    pub attachments: Vec<PathBuf>,
    pub running_turn: Option<TurnId>,
    /// When the running turn started (for the status slot elapsed time).
    pub running_since_ms: Option<u64>,
    /// Tool calls seen in the running turn.
    pub tool_calls: usize,
    /// Cumulative input tokens (context ring).
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// The session's last error line for the status slot.
    pub last_error: Option<String>,
    /// A plan turn number waiting for approval.
    pub plan_waiting: Option<u32>,
    /// Inline session rename draft while that edit is open.
    pub rename: Option<String>,
    /// A turn start is with the daemon: Send stays disabled and the draft in place
    /// until TurnStarted or the error reply.
    pub sending: bool,
}

impl Default for SessionUi {
    fn default() -> Self {
        Self {
            model: TranscriptModel::default(),
            list: VirtualList::new(30.0),
            transcript_load: TranscriptLoad::Unrequested,
            transcript_seq: 0,
            transcript_backlog: BTreeMap::new(),
            draft: String::new(),
            attachments: Vec::new(),
            running_turn: None,
            running_since_ms: None,
            tool_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            last_error: None,
            plan_waiting: None,
            rename: None,
            sending: false,
        }
    }
}

/// What the UI knows about the code index: the last daemon-wide view, live per-project
/// phases folded from `index.phase` hub events, and the local install-dialog surface.
/// The daemon is the truth; everything here is derived and replaced on refresh.
pub struct IndexState {
    /// Installed backend kind (`None` until the first status reply).
    pub backend: forge_core::index::IndexKind,
    pub version: Option<String>,
    /// Automatic indexing flag; default on, matching the daemon's own default.
    pub auto: bool,
    /// Per-project phases: status replies replace them, hub events update single entries.
    pub phases: HashMap<forge_core::ProjectId, forge_core::index::IndexPhase>,
    /// Whether a status call was issued on this connection.
    pub status_requested: bool,
    /// An install command is in flight; the chip shows Installing until its reply.
    pub installing: bool,
    pub install_dialog: Option<crate::index_install::InstallDialog>,
}

impl Default for IndexState {
    fn default() -> Self {
        IndexState {
            backend: forge_core::index::IndexKind::None,
            version: None,
            auto: true,
            phases: HashMap::new(),
            status_requested: false,
            installing: false,
            install_dialog: None,
        }
    }
}

impl IndexState {
    pub fn apply_view(&mut self, view: &forge_core::index::IndexView) {
        self.backend = view.backend;
        self.version = view.version.clone();
        self.auto = view.auto;
        self.phases = view.projects.iter().cloned().collect();
    }

    /// The open project's phase, or the backend-only state when nothing is open.
    pub fn phase(&self, project: Option<forge_core::ProjectId>) -> forge_core::index::IndexPhase {
        if let Some(project) = project
            && let Some(phase) = self.phases.get(&project)
        {
            return phase.clone();
        }
        match self.backend {
            forge_core::index::IndexKind::None => forge_core::index::IndexPhase::NotInstalled,
            forge_core::index::IndexKind::CodeGraph if !self.auto => {
                forge_core::index::IndexPhase::Off
            }
            forge_core::index::IndexKind::CodeGraph => forge_core::index::IndexPhase::Off,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentLists {
    pub reading: HashMap<crate::agent::port::PortCommandId, forge_core::acp::AgentId>,
    pub read_errors: HashMap<forge_core::acp::AgentId, String>,
    pub add_error: Option<String>,
}

impl AgentLists {
    pub fn is_reading(&self, agent: &forge_core::acp::AgentId) -> bool {
        self.reading.values().any(|reading| reading == agent)
    }

    pub fn read_error(&self, agent: &forge_core::acp::AgentId) -> Option<&str> {
        self.read_errors.get(agent).map(String::as_str)
    }

    pub fn track_read(
        &mut self,
        command: crate::agent::port::PortCommandId,
        agent: forge_core::acp::AgentId,
    ) {
        self.read_errors.remove(&agent);
        self.reading.insert(command, agent);
    }
}

/// Everything the agentic screen knows, fed only by port events.
pub struct AgentState {
    pub connection: crate::agent::port::PortConnection,
    pub project: Option<Project>,
    /// Git branch of the project, when it is a git worktree.
    pub branch: Option<String>,
    /// Sessions of the open project, store order.
    pub sessions: Vec<SessionRow>,
    pub selected: Option<SessionId>,
    pub engines: Vec<EngineInfo>,
    /// Whether the "Update model lists" switch is on (D134).
    pub model_updates: bool,
    pub agent_lists: AgentLists,
    pub session_ui: HashMap<SessionId, SessionUi>,
    /// Set when a new session was just created: the composer takes focus next frame.
    pub focus_composer: bool,
    /// Set when the project changes: the shell asks for the session list.
    pub sessions_stale: bool,
    pub engines_requested: bool,
    /// Rewind confirmation target: `(session, checkpoint)`.
    pub rewind_dialog: Option<(SessionId, u32)>,
    pub delete_dialog: Option<SessionId>,
    /// Whether the project has no git, for the "no checkpoints" note.
    pub no_checkpoints: bool,
    /// Start-turn command ids awaiting their reply, mapped to the session that sent them.
    pub pending_sends: HashMap<crate::agent::port::PortCommandId, SessionId>,
    /// Transcript-load command ids awaiting their reply, mapped to their session.
    pub pending_transcripts: HashMap<crate::agent::port::PortCommandId, SessionId>,
    /// Highest applied event seq. Daemon events at or below it are replays and dropped,
    /// so a resubscribe after a reconnect never folds the same event twice.
    pub last_seq: u64,
    /// Sessions deleted through the UI. A replayed `session.updated` must not resurrect them.
    pub deleted_sessions: std::collections::HashSet<SessionId>,
    /// The store kv's last-opened root, waiting for the shell to open it through the port.
    pub pending_open_root: Option<PathBuf>,
    /// Whether the last-project kv was ever requested (the shell asks once per run).
    pub last_project_requested: bool,
    pub heads: HashMap<SessionId, HeadsModel>,
    /// Leads whose head list was requested since this UI process started.
    pub heads_requested: std::collections::HashSet<SessionId>,
    pub diff_view: Option<DiffViewState>,
    pub index: IndexState,
    /// Known projects for the project menu, most recently used first.
    pub recent_projects: Vec<Project>,
    /// Whether the project list is fresh; cleared when a project opens so the menu re-reads it.
    pub projects_requested: bool,
    pub pending_reveal: Option<RevealRequest>,
}

pub const REVEAL_MAX_AGE_MS: i64 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevealRequest {
    pub path: PathBuf,
    pub line: Option<u32>,
}

impl Default for AgentState {
    fn default() -> Self {
        Self {
            connection: crate::agent::port::PortConnection::Connecting,
            project: None,
            branch: None,
            sessions: Vec::new(),
            selected: None,
            engines: Vec::new(),
            model_updates: true,
            agent_lists: AgentLists::default(),
            session_ui: HashMap::new(),
            focus_composer: false,
            sessions_stale: false,
            engines_requested: false,
            rewind_dialog: None,
            delete_dialog: None,
            no_checkpoints: false,
            pending_sends: HashMap::new(),
            pending_transcripts: HashMap::new(),
            last_seq: 0,
            deleted_sessions: std::collections::HashSet::new(),
            pending_open_root: None,
            last_project_requested: false,
            recent_projects: Vec::new(),
            projects_requested: false,
            heads: HashMap::new(),
            heads_requested: std::collections::HashSet::new(),
            diff_view: None,
            index: IndexState::default(),
            pending_reveal: None,
        }
    }
}

fn topic_session(topic: &Topic) -> Option<SessionId> {
    topic
        .as_str()
        .strip_prefix("session:")
        .and_then(|rest| rest.parse::<i64>().ok())
        .map(SessionId)
}

fn topic_heads(topic: &Topic) -> Option<SessionId> {
    topic
        .as_str()
        .strip_prefix("heads:")
        .and_then(|rest| rest.parse::<i64>().ok())
        .map(SessionId)
}

impl AgentState {
    pub fn selected_row(&self) -> Option<&SessionRow> {
        let id = self.selected?;
        self.sessions.iter().find(|row| row.session.id == id)
    }

    /// The selected session's UI state, creating it on first use.
    pub fn selected_ui(&mut self) -> Option<&mut SessionUi> {
        let id = self.selected?;
        Some(self.session_ui.entry(id).or_default())
    }

    /// UI state for one session, creating it on first use.
    pub fn ui_for(&mut self, session: SessionId) -> &mut SessionUi {
        self.session_ui.entry(session).or_default()
    }

    /// Remember which session a start-turn command belongs to and disable its Send button
    /// until the reply. The draft deliberately stays in the composer: it clears when the
    /// turn starts, or stays for editing when the start fails.
    pub fn track_send(&mut self, command: crate::agent::port::PortCommandId, session: SessionId) {
        self.pending_sends.insert(command, session);
        self.ui_for(session).sending = true;
    }

    /// Whether selecting this session must start its stored-transcript load.
    pub fn transcript_needs_load(&self, session: SessionId) -> bool {
        self.session_ui
            .get(&session)
            .map(|ui| ui.transcript_load == TranscriptLoad::Unrequested)
            .unwrap_or(true)
    }

    pub fn track_transcript_load(
        &mut self,
        command: crate::agent::port::PortCommandId,
        session: SessionId,
    ) {
        self.pending_transcripts.insert(command, session);
        self.ui_for(session).transcript_load = TranscriptLoad::Loading;
    }

    /// Running turn count across sessions, for the title-bar chip and status bar.
    pub fn running_count(&self) -> usize {
        running_count_including_heads(self)
    }

    pub fn engine(&self, kind: forge_core::engine::EngineKind) -> Option<&EngineInfo> {
        self.engines.iter().find(|info| info.kind == kind)
    }

    /// Any detected engine exists; without one the composer shows the install empty state.
    pub fn any_engine_installed(&self) -> bool {
        self.engines.iter().any(|info| info.installed)
    }

    pub fn apply(&mut self, event: &PortEvent) {
        match event {
            PortEvent::Connection(connection) => {
                if matches!(connection, PortConnection::Connected { .. }) {
                    // A reconnect reuses the same event seqs, but head and index snapshots are
                    // command responses rather than topic replay; ask once per connection.
                    self.heads_requested.clear();
                    self.index.status_requested = false;
                }
                self.connection = connection.clone();
            }
            PortEvent::Command {
                id,
                operation,
                result,
            } => self.apply_command(*id, *operation, result),
            PortEvent::Daemon(event) => self.apply_daemon(event),
            PortEvent::TerminalData { .. } | PortEvent::TerminalDropped { .. } => {}
        }
    }

    fn apply_command(
        &mut self,
        command: crate::agent::port::PortCommandId,
        operation: PortOperation,
        result: &Result<PortOutcome, String>,
    ) {
        // Transcript loads are session-scoped wherever the user has since navigated. Stored
        // events and the live backlog merge by seq so events cannot fold out of order.
        if operation == PortOperation::LoadTranscript
            && let Some(session) = self.pending_transcripts.remove(&command)
        {
            match result {
                Ok(PortOutcome::TranscriptLoaded {
                    session: loaded,
                    events,
                }) if *loaded == session => {
                    let mut ordered = BTreeMap::new();
                    for event in events {
                        ordered.insert(event.seq.0, event.clone());
                    }
                    let backlog = std::mem::take(&mut self.ui_for(session).transcript_backlog);
                    for (seq, event) in backlog {
                        ordered.insert(seq, event);
                    }
                    self.ui_for(session).transcript_load = TranscriptLoad::Loaded;
                    for event in ordered.values() {
                        self.fold_session_event(session, event);
                    }
                }
                Err(message) => {
                    // Do not retry forever when the store cannot be read: keep the live
                    // events and surface the failure instead.
                    let backlog = std::mem::take(&mut self.ui_for(session).transcript_backlog);
                    self.ui_for(session).transcript_load = TranscriptLoad::Loaded;
                    for event in backlog.values() {
                        self.fold_session_event(session, event);
                    }
                    self.ui_for(session).last_error = Some(message.clone());
                }
                _ => {}
            }
            return;
        }
        // Start-turn outcomes belong to the session that sent them, wherever the user
        // has since navigated. The draft stays until TurnStarted; an error re-enables Send.
        if operation == PortOperation::StartTurn
            && let Some(session) = self.pending_sends.remove(&command)
        {
            // On success the session stays in `sending` until TurnStarted clears the draft;
            // only the error reply ends the wait here.
            if let Err(message) = result {
                let ui = self.ui_for(session);
                ui.sending = false;
                ui.last_error = Some(message.clone());
            }
            return;
        }
        if matches!(
            operation,
            PortOperation::ReadAgentOptions | PortOperation::AddAgent | PortOperation::RemoveAgent
        ) {
            let reading = self.agent_lists.reading.remove(&command);
            match result {
                Ok(PortOutcome::Engines {
                    engines,
                    model_updates,
                }) => {
                    self.engines = engines.clone();
                    self.model_updates = *model_updates;
                    if operation != PortOperation::ReadAgentOptions {
                        self.agent_lists.add_error = None;
                    }
                }
                Err(message) => match reading {
                    Some(agent) => {
                        self.agent_lists.read_errors.insert(agent, message.clone());
                    }
                    None => self.agent_lists.add_error = Some(message.clone()),
                },
                Ok(_) => {}
            }
            return;
        }
        if operation == PortOperation::Heads {
            match result {
                Ok(PortOutcome::Heads { lead, reply }) => match reply {
                    forge_core::hydra::HeadReply::Listed(view) => {
                        self.heads
                            .entry(*lead)
                            .or_default()
                            .apply_list(view.clone());
                    }
                    forge_core::hydra::HeadReply::Diff(diff) => {
                        let mut view = DiffViewState::new(diff.clone());
                        if let Some(row) = self
                            .heads
                            .get(lead)
                            .and_then(|model| model.head(diff.head))
                            .map(|head| head.row.clone())
                        {
                            view = view.with_head_row(&row);
                        }
                        self.diff_view = Some(view);
                    }
                    forge_core::hydra::HeadReply::Interrupted(row)
                    | forge_core::hydra::HeadReply::Sent(row) => {
                        self.heads.entry(*lead).or_default().apply_event(
                            &forge_core::hydra::HeadEvent::Created { head: row.clone() },
                        );
                    }
                    _ => {}
                },
                Err(message) => {
                    if let Some(id) = self.selected {
                        self.ui_for(id).last_error = Some(message.clone());
                    }
                }
                _ => {}
            }
            return;
        }
        if operation == PortOperation::Index {
            if let Ok(PortOutcome::Index { call, reply }) = result {
                match (&reply.result, call) {
                    (
                        Ok(forge_core::index::IndexReply::View { view })
                        | Ok(forge_core::index::IndexReply::Installed { view }),
                        _,
                    ) => {
                        self.index.apply_view(view);
                        self.index.installing = false;
                        if matches!(
                            reply.result,
                            Ok(forge_core::index::IndexReply::Installed { .. })
                        ) {
                            self.index.install_dialog = None;
                        }
                    }
                    (Ok(forge_core::index::IndexReply::Plan { plan }), _) => {
                        if let Some(dialog) = &mut self.index.install_dialog
                            && dialog.dest.as_ref() == Some(&plan.dest)
                        {
                            dialog.plan = Some(plan.clone());
                        }
                    }
                    (
                        Ok(forge_core::index::IndexReply::Ok),
                        forge_core::index::IndexCall::SetAuto { auto },
                    ) => {
                        self.index.auto = *auto;
                    }
                    (Err(err), _) => {
                        let message = err.to_string();
                        if matches!(call, forge_core::index::IndexCall::Install { .. }) {
                            self.index.installing = false;
                            if let Some(dialog) = &mut self.index.install_dialog {
                                dialog.installing = false;
                                dialog.error = Some(message.clone());
                            }
                        }
                        if let Some(id) = self.selected {
                            self.ui_for(id).last_error = Some(message);
                        }
                    }
                    _ => {}
                }
            }
            if let Err(message) = result {
                self.index.installing = false;
                if let Some(dialog) = &mut self.index.install_dialog {
                    dialog.installing = false;
                    dialog.error = Some(message.clone());
                }
            }
            return;
        }
        match (operation, result) {
            (_, Err(message)) => {
                if let Some(id) = self.selected {
                    self.ui_for(id).last_error = Some(message.clone());
                }
            }
            (PortOperation::OpenProject, Ok(PortOutcome::ProjectOpened { project, branch })) => {
                self.branch = branch.clone();
                self.projects_requested = false;
                let changed = self.project.as_ref().map(|p| p.id) != Some(project.id);
                self.project = Some(project.clone());
                if changed {
                    self.sessions.clear();
                    self.selected = None;
                    self.session_ui.clear();
                    self.deleted_sessions.clear();
                    self.sessions_stale = true;
                }
            }
            (
                PortOperation::ListSessions,
                Ok(PortOutcome::SessionsListed { project, sessions }),
            ) => {
                if self.project.as_ref().map(|p| p.id) == Some(*project) {
                    self.sessions = sessions.clone();
                    if self.selected.is_none()
                        || !self
                            .sessions
                            .iter()
                            .any(|row| Some(row.session.id) == self.selected)
                    {
                        self.selected = self.sessions.first().map(|row| row.session.id);
                    }
                }
            }
            (PortOperation::ListProjects, Ok(PortOutcome::ProjectsListed { projects })) => {
                self.recent_projects = projects.clone();
            }
            (
                PortOperation::Engines,
                Ok(PortOutcome::Engines {
                    engines,
                    model_updates,
                }),
            ) => {
                self.engines = engines.clone();
                self.model_updates = *model_updates;
            }
            (PortOperation::LoadLastProject, Ok(PortOutcome::LastProjectLoaded { root })) => {
                // A project the user opened while the kv read was in flight wins.
                if self.project.is_none() {
                    self.pending_open_root = root.clone();
                }
            }
            (PortOperation::CreateSession, Ok(PortOutcome::SessionCreated { session })) => {
                if !self
                    .sessions
                    .iter()
                    .any(|row| row.session.id == session.session.id)
                {
                    self.sessions.push(session.clone());
                }
                self.selected = Some(session.session.id);
                // A session created in this UI process has no hidden earlier history: live
                // events are already the whole transcript and need no baseline load.
                self.ui_for(session.session.id).transcript_load = TranscriptLoad::Loaded;
                self.focus_composer = true;
            }
            (PortOperation::UpdateSession, Ok(PortOutcome::SessionUpdated { session })) => {
                self.replace_row(session.clone());
            }
            (PortOperation::DeleteSession, Ok(PortOutcome::SessionDeleted { session })) => {
                self.sessions.retain(|row| row.session.id != *session);
                self.session_ui.remove(session);
                self.deleted_sessions.insert(*session);
                if self.selected == Some(*session) {
                    self.selected = self.sessions.first().map(|row| row.session.id);
                }
            }
            _ => {}
        }
    }

    fn replace_row(&mut self, row: SessionRow) {
        // Replayed or foreign updates must not mutate the sidebar: rows of another project
        // never appear, head sessions stay inside the Heads panel, and a session deleted
        // here stays deleted.
        if self.deleted_sessions.contains(&row.session.id) {
            return;
        }
        if self
            .heads
            .values()
            .flat_map(|model| model.rows())
            .any(|head| head.row.session == row.session.id)
        {
            return;
        }
        if let Some(project) = &self.project
            && row.session.project != project.id
        {
            return;
        }
        if let Some(existing) = self
            .sessions
            .iter_mut()
            .find(|existing| existing.session.id == row.session.id)
        {
            *existing = row;
        } else {
            self.sessions.push(row);
        }
    }

    fn fold_session_event(&mut self, session: SessionId, event: &Event) {
        if event.seq.0 <= self.ui_for(session).transcript_seq {
            return;
        }
        self.ui_for(session).transcript_seq = event.seq.0;
        // Track turn lifecycle for the Stop button before the transcript folds the event.
        if event.kind == "turn.started"
            && let Ok(AgentEvent::TurnStarted {
                turn,
                mode,
                approves_plan,
                ..
            }) = serde_json::from_value::<AgentEvent>(event.payload.clone())
        {
            let ui = self.ui_for(session);
            ui.running_turn = Some(turn);
            ui.running_since_ms = Some(event.at_ms.max(0) as u64);
            ui.tool_calls = 0;
            if ui.sending {
                // The prompt is in the transcript now; the composer clears what was sent.
                ui.sending = false;
                ui.draft.clear();
                ui.attachments.clear();
            }
            if mode == AgentMode::Build && approves_plan.is_some() {
                ui.plan_waiting = None;
            }
        }
        if event.kind == "turn.ended"
            && let Ok(AgentEvent::TurnEnded { end, usage, .. }) =
                serde_json::from_value::<AgentEvent>(event.payload.clone())
        {
            let ui = self.ui_for(session);
            ui.running_turn = None;
            ui.running_since_ms = None;
            ui.input_tokens = ui
                .input_tokens
                .saturating_add(usage.input_tokens.unwrap_or(0));
            ui.output_tokens = ui
                .output_tokens
                .saturating_add(usage.output_tokens.unwrap_or(0));
            match end {
                TurnEnd::Interrupted => ui.last_error = Some("interrupted".to_owned()),
                TurnEnd::TimedOut { .. } => ui.last_error = Some("timed out".to_owned()),
                TurnEnd::Failed { .. } => ui.last_error = Some("turn failed".to_owned()),
                TurnEnd::Completed { .. } => ui.last_error = None,
            }
        }
        if event.kind == "engine.tool_call_started" {
            self.ui_for(session).tool_calls += 1;
        }
        let ui = self.ui_for(session);
        let _ = ui.model.apply(event);
    }

    fn fold_editor_open(&mut self, event: &Event) {
        let Some(open) = &self.project else {
            return;
        };
        let age = forge_core::now_ms().saturating_sub(event.at_ms);
        if age > REVEAL_MAX_AGE_MS {
            return;
        }
        let project = event
            .payload
            .get("project")
            .and_then(serde_json::Value::as_i64);
        if project != Some(open.id.0) {
            return;
        }
        let Some(raw) = event
            .payload
            .get("path")
            .and_then(serde_json::Value::as_str)
        else {
            return;
        };
        let Ok(relative) = forge_core::surface::editor::project_relative(raw) else {
            return;
        };
        let line = event
            .payload
            .get("line")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n >= 1);
        self.pending_reveal = Some(RevealRequest {
            path: open.root.join(relative),
            line,
        });
    }

    fn apply_daemon(&mut self, event: &Event) {
        // Replay dedup: the resubscribe-after-reconnect overlap and any repeated replay
        // fold every event exactly once.
        if event.seq.0 <= self.last_seq {
            return;
        }
        self.last_seq = event.seq.0;
        // Sidebar rows: session.updated arrives on the project topic with the full row.
        if event.kind == "session.updated"
            && let Ok(AgentEvent::SessionUpdated(row)) =
                serde_json::from_value::<AgentEvent>(event.payload.clone())
        {
            self.replace_row(row);
            return;
        }
        if event.kind == "checkpoint.created"
            && let Some(tracked) = event.payload.get("tracked").and_then(|v| v.as_bool())
            && !tracked
        {
            self.no_checkpoints = true;
        }
        if event.kind == forge_core::surface::editor::EVENT_KIND {
            self.fold_editor_open(event);
            return;
        }
        if event.kind == "index.phase" {
            let project = event
                .payload
                .get("project")
                .and_then(|value| value.get("0"))
                .or_else(|| event.payload.get("project"))
                .and_then(serde_json::Value::as_i64)
                .map(forge_core::ProjectId);
            let phase = event.payload.get("phase").cloned().and_then(|value| {
                serde_json::from_value::<forge_core::index::IndexPhase>(value).ok()
            });
            if let (Some(project), Some(phase)) = (project, phase) {
                self.index.phases.insert(project, phase);
            }
            return;
        }
        if let Some(lead) = topic_heads(&event.topic) {
            if let Ok(head_event) =
                serde_json::from_value::<forge_core::hydra::HeadEvent>(event.payload.clone())
            {
                self.heads.entry(lead).or_default().apply_event(&head_event);
                // Head sessions are implementation details of the pair. They must never
                // become sidebar sessions even though the store emits ordinary rows for them.
                let head_sessions = self
                    .heads
                    .values()
                    .flat_map(|model| model.rows().map(|head| head.row.session))
                    .collect::<std::collections::HashSet<_>>();
                self.sessions
                    .retain(|row| !head_sessions.contains(&row.session.id));
            }
            return;
        }
        let Some(session) = topic_session(&event.topic) else {
            return;
        };
        if event.kind.starts_with("engine.")
            && let Ok(engine_event) =
                serde_json::from_value::<forge_core::engine::EngineEvent>(event.payload.clone())
        {
            for model in self.heads.values_mut() {
                if model.apply_engine_event(session, &engine_event) {
                    break;
                }
            }
        }
        // Once a project is open, events of sessions it does not contain are foreign or
        // long-deleted: folding them would build transcript state for every session ever.
        if self.project.is_some() && !self.sessions.iter().any(|row| row.session.id == session) {
            return;
        }
        // Session events stay in seq order. Until the stored transcript baseline has loaded,
        // buffer live events; otherwise an event after restart could fold before older history.
        if self.ui_for(session).transcript_load == TranscriptLoad::Loaded {
            self.fold_session_event(session, event);
        } else {
            self.ui_for(session)
                .transcript_backlog
                .insert(event.seq.0, event.clone());
        }
    }
}

/// Running agents visible to the UI: ordinary running sessions plus running Hydra heads.
/// Head sessions are hidden from the session list, so counting both does not double count them.
pub fn running_count_including_heads(state: &AgentState) -> usize {
    let sessions = state
        .sessions
        .iter()
        .filter(|row| row.status == SessionStatus::Running)
        .count();
    sessions
        + state
            .heads
            .values()
            .map(HeadsModel::running_count)
            .sum::<usize>()
}

/// Compact Hydra status text for the composer status slot.
pub fn hydra_status_text(lead_running: bool, model: &HeadsModel) -> Option<String> {
    model.rows().next()?;
    fn urgency(phase: forge_core::hydra::HeadPhase) -> u8 {
        use forge_core::hydra::HeadPhase;
        match phase {
            HeadPhase::Escaped | HeadPhase::Failed => 0,
            HeadPhase::Running => 1,
            HeadPhase::Paused => 2,
            HeadPhase::Done => 3,
            HeadPhase::Closed => 4,
        }
    }
    let mut rows = model.rows().collect::<Vec<_>>();
    rows.sort_by_key(|head| (urgency(head.row.phase), head.row.id));
    let mut parts = vec![if lead_running {
        "Lead working".to_owned()
    } else {
        "Lead waiting".to_owned()
    }];
    for head in rows
        .into_iter()
        .filter(|head| {
            !matches!(
                head.row.phase,
                forge_core::hydra::HeadPhase::Paused
                    | forge_core::hydra::HeadPhase::Done
                    | forge_core::hydra::HeadPhase::Closed
            )
        })
        .take(3)
    {
        parts.push(format!(
            "{} {}",
            head_display_name(&head.row),
            role_verb(model, &head.row)
        ));
    }
    Some(parts.join(" · "))
}

/// Split sessions into the sidebar's Active (running or waiting) and Earlier groups.
/// Earlier sorts by `last_active_ms`, newest first.
pub fn split_active_earlier(rows: &[SessionRow]) -> (Vec<SessionRow>, Vec<SessionRow>) {
    let mut active = Vec::new();
    let mut earlier = Vec::new();
    for row in rows {
        if matches!(
            row.status,
            SessionStatus::Running | SessionStatus::PlanWaiting
        ) {
            active.push(row.clone());
        } else {
            earlier.push(row.clone());
        }
    }
    earlier.sort_by_key(|row| std::cmp::Reverse(row.last_active_ms));
    (active, earlier)
}

/// Case-insensitive substring filter over session titles.
pub fn filter_sessions(rows: &[SessionRow], query: &str) -> Vec<SessionRow> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|row| row.session.title.to_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// Sidebar relative time: `now` within the minute, minutes within the hour, hours within
/// a day, then days and weeks.
pub fn relative_time(at_ms: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(at_ms);
    let minutes = elapsed / 60_000;
    if minutes < 1 {
        return "now".to_owned();
    }
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}h");
    }
    let days = hours / 24;
    if days < 7 {
        return format!("{days}d");
    }
    format!("{}w", days / 7)
}

pub fn status_label(row: &SessionRow) -> &'static str {
    match row.status {
        SessionStatus::Running => "running",
        SessionStatus::PlanWaiting => "needs you",
        SessionStatus::Idle => "idle",
    }
}

/// The composer status slot's one item, in urgency order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusSlot {
    /// A plan waits for the user's approval.
    PlanWaiting,
    /// A turn is running: elapsed seconds and tool calls so far.
    Running { seconds: u64, tool_calls: usize },
    /// A Hydra pair's lead and head summary; the row owns a Stop all button.
    Hydra { text: String },
    /// The last turn failed or was stopped.
    Error(String),
}

/// Pick the most urgent status-slot item for a session. `None` hides the slot.
pub fn status_slot(ui: &SessionUi, now_ms_value: u64) -> Option<StatusSlot> {
    if ui.plan_waiting.is_some() {
        return Some(StatusSlot::PlanWaiting);
    }
    if let Some(since) = ui.running_since_ms {
        return Some(StatusSlot::Running {
            seconds: now_ms_value.saturating_sub(since) / 1000,
            tool_calls: ui.tool_calls,
        });
    }
    ui.last_error.clone().map(StatusSlot::Error)
}

/// Does the effort chip show for this engine? Hidden when the engine cannot take effort.
pub fn effort_visible(info: Option<&EngineInfo>) -> bool {
    info.map(|info| info.capabilities.effort).unwrap_or(false)
}

/// Effort levels the selected engine is known to accept. Empty means no effort picker.
pub fn effort_levels(info: Option<&EngineInfo>) -> &'static [&'static str] {
    const CLAUDE: &[&str] = &["low", "medium", "high", "xhigh", "max"];
    const CODEX: &[&str] = &["low", "medium", "high", "xhigh"];
    let Some(info) = info.filter(|info| info.capabilities.effort) else {
        return &[];
    };
    match info.kind {
        forge_core::engine::EngineKind::Claude => CLAUDE,
        forge_core::engine::EngineKind::Codex => CODEX,
        _ => &[],
    }
}

/// Build the `StartTurn` a Send click issues from composer state.
pub fn build_start_turn(
    session: SessionId,
    prompt: String,
    settings: &forge_core::agent::SessionSettings,
    attachments: Vec<PathBuf>,
    approves_plan: Option<u32>,
) -> StartTurn {
    let spec = settings.effective_engine_spec();
    let acp = spec.agent.map(|agent| {
        settings
            .acp
            .clone()
            .filter(|acp| acp.agent == agent)
            .unwrap_or_else(|| forge_core::acp::AcpSelection::new(agent))
    });
    StartTurn {
        session,
        prompt,
        mode: settings.mode,
        engine: spec.engine,
        model: spec.model,
        effort: spec.effort,
        attachments,
        approves_plan,
        acp,
    }
}

/// Context-window size for the ring. `None` hides the ring.
pub fn context_window_tokens(
    engine: forge_core::engine::EngineKind,
    model: Option<&str>,
) -> Option<u64> {
    use forge_core::engine::EngineKind;
    match engine {
        EngineKind::Claude | EngineKind::AnthropicApi => match model {
            None => Some(200_000),
            Some(m) if m.contains("opus") || m.contains("sonnet") || m.contains("haiku") => {
                Some(200_000)
            }
            Some(_) => None,
        },
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use forge_core::agent::SessionSettings;
    use forge_core::{ProjectId, Session};

    fn row(id: i64, title: &str, status: SessionStatus, last_active: u64) -> SessionRow {
        SessionRow {
            session: Session {
                id: SessionId(id),
                project: ProjectId(1),
                title: title.to_owned(),
                created_at_ms: 1,
            },
            status,
            last_active_ms: last_active as i64,
            checkpoint: None,
            settings: SessionSettings::default(),
        }
    }

    #[test]
    fn sessions_split_active_and_earlier() {
        let rows = vec![
            row(1, "a", SessionStatus::Idle, 100),
            row(2, "b", SessionStatus::Running, 50),
            row(3, "c", SessionStatus::PlanWaiting, 10),
            row(4, "d", SessionStatus::Idle, 200),
        ];
        let (active, earlier) = split_active_earlier(&rows);
        assert_eq!(
            active.iter().map(|r| r.session.id.0).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(
            earlier.iter().map(|r| r.session.id.0).collect::<Vec<_>>(),
            vec![4, 1],
            "earlier sorts by last active, newest first"
        );
    }

    #[test]
    fn filter_matches_case_insensitive() {
        let rows = vec![
            row(1, "Blog pagination", SessionStatus::Idle, 1),
            row(2, "Admin LOGIN flow", SessionStatus::Idle, 2),
        ];
        assert_eq!(filter_sessions(&rows, "login").len(), 1);
        assert_eq!(filter_sessions(&rows, "BLOG").len(), 1);
        assert_eq!(filter_sessions(&rows, "").len(), 2);
        assert!(filter_sessions(&rows, "zzz").is_empty());
    }

    #[test]
    fn status_slot_picks_most_urgent() {
        let mut ui = SessionUi::default();
        ui.last_error = Some("failed".to_owned());
        ui.running_since_ms = Some(1000);
        ui.tool_calls = 5;
        ui.plan_waiting = Some(2);
        assert_eq!(status_slot(&ui, 61_000), Some(StatusSlot::PlanWaiting));
        ui.plan_waiting = None;
        assert_eq!(
            status_slot(&ui, 61_000),
            Some(StatusSlot::Running {
                seconds: 60,
                tool_calls: 5
            })
        );
        ui.running_since_ms = None;
        assert_eq!(
            status_slot(&ui, 61_000),
            Some(StatusSlot::Error("failed".to_owned()))
        );
        ui.last_error = None;
        assert_eq!(status_slot(&ui, 61_000), None);
    }

    #[test]
    fn effort_chip_hidden_without_capability() {
        use forge_core::engine::{Capabilities, EngineKind};
        let capabilities = Capabilities {
            streaming_text: true,
            thinking: true,
            tool_calls: true,
            usage: true,
            exact_cost: true,
            resume: true,
            plan_usage: false,
            effort: false,
        };
        let mut info = EngineInfo {
            kind: EngineKind::Claude,
            command: "claude".to_owned(),
            installed: true,
            version: None,
            capabilities,
            models: Vec::new(),
            models_source: None,
            model_choices: vec![],
            acp: None,
        };
        assert!(!effort_visible(Some(&info)));
        info.capabilities.effort = true;
        assert!(effort_visible(Some(&info)));
        assert!(!effort_visible(None));
    }
}
