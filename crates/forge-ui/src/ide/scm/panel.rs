//! Stateful source-control panel behind the additive repo port boundary.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{RichText, Ui, vec2};
use forge_core::ProjectId;
use forge_core::ipc_repo::{
    BranchList, DiffSide, FileDiff, Hunk, HunkRef, RepoError, RepoOutcome, RepoRequest, RepoStatus,
    StageOp, StatusEntry, StatusState,
};

use crate::agent::{AgentPort, PortCommandId, PortEvent, PortOperation, PortOutcome};
use crate::ide::scm::branch_popup::{BranchAction, BranchPopupState, show_branch_popup};
use crate::ide::scm::diff_view::{DiffAction, show_diff};
use crate::ide::scm::{group_entries, is_staged};
use crate::theme::{Theme, font_medium, font_semibold};

const POLL_INTERVAL: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, PartialEq, Eq)]
enum DiscardTarget {
    File(String),
    Hunk(HunkRef),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowAction {
    Select { path: String, side: DiffSide },
    StageFile(String),
    UnstageFile(String),
    DiscardFile(String),
}

/// Source-control panel state. Git operations are asynchronous port commands; this panel
/// keeps only the latest domain snapshots and enough request correlation to refresh them.
#[derive(Default)]
pub struct ScmPanel {
    project: Option<ProjectId>,
    status: Option<RepoStatus>,
    status_error: Option<RepoError>,
    branches: Option<BranchList>,
    diffs: HashMap<(String, DiffSide), FileDiff>,
    selected: Option<(String, DiffSide)>,
    commit_message: String,
    notice: Option<String>,
    error_notice: bool,
    confirm_discard: Option<DiscardTarget>,
    branch_popup: BranchPopupState,
    pending: HashMap<PortCommandId, RepoRequest>,
    last_refresh: Option<Instant>,
    refresh_requested: bool,
}

impl ScmPanel {
    /// Attach a project. A project change drops every repository snapshot and starts fresh.
    pub fn sync_project(&mut self, project: Option<ProjectId>, port: &mut dyn AgentPort) {
        if self.project == project {
            return;
        }
        let keep_message = std::mem::take(&mut self.commit_message);
        *self = Self::default();
        self.commit_message = keep_message;
        self.project = project;
        if project.is_some() {
            self.refresh(port);
        }
    }

    /// Send a status/branch/diff refresh when that request is not already in flight.
    pub fn refresh(&mut self, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        self.last_refresh = Some(Instant::now());
        self.refresh_requested = false;
        if !self
            .pending
            .values()
            .any(|request| matches!(request, RepoRequest::Status { .. }))
        {
            self.send(port, RepoRequest::Status { project });
        }
        if !self
            .pending
            .values()
            .any(|request| matches!(request, RepoRequest::Branches { .. }))
        {
            self.send(port, RepoRequest::Branches { project });
        }
        if let Some((path, side)) = self.selected.clone() {
            let needed = RepoRequest::Diff {
                project,
                path,
                side,
            };
            if !self.pending.values().any(|request| *request == needed) {
                self.send(port, needed);
            }
        }
    }

    /// Ask for a refresh at the next frame, used by file saves and external wiring.
    pub fn request_refresh(&mut self) {
        self.refresh_requested = true;
    }

    /// Apply one drained port event. Turn-end checkpoints make both status and gutter bases stale.
    pub fn apply_port_event(&mut self, event: &PortEvent, port: &mut dyn AgentPort) {
        if let PortEvent::Daemon(event) = event
            && matches!(event.kind.as_str(), "turn.ended" | "checkpoint.created")
        {
            self.request_refresh();
        }
        let PortEvent::Command {
            id,
            operation: PortOperation::Repo,
            result,
        } = event
        else {
            return;
        };
        self.pending.remove(id);
        match result {
            Ok(PortOutcome::Repo { request, reply }) => {
                self.handle_reply(request.clone(), &reply.result, port);
            }
            Ok(_) => {}
            Err(message) => self.set_error(format!("Git request failed: {message}")),
        }
    }

    /// Latest successful repository status.
    pub fn status(&self) -> Option<&RepoStatus> {
        self.status.as_ref()
    }

    /// Current grouped entries. Empty until the first successful status reply.
    pub fn groups(&self) -> crate::ide::scm::ScmGroups {
        group_entries(
            self.status
                .as_ref()
                .map(|status| status.entries.as_slice())
                .unwrap_or(&[]),
        )
    }

    /// Whether Commit is enabled: at least one staged path and a non-empty message.
    pub fn commit_enabled(&self) -> bool {
        !self.commit_message.trim().is_empty()
            && self
                .status
                .as_ref()
                .is_some_and(|status| status.entries.iter().any(is_staged))
    }

    /// The current user-visible notice, used by tests as well as the banner.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The typed commit message, exposed for focused state tests.
    pub fn commit_message(&self) -> &str {
        &self.commit_message
    }

    /// Set the commit message as the input widget would.
    pub fn set_commit_message(&mut self, message: impl Into<String>) {
        self.commit_message = message.into();
    }

    /// Seed status in focused tests and screenshot sample mode.
    pub fn seed_status_for_test(&mut self, status: RepoStatus) {
        self.status_error = None;
        self.status = Some(status);
    }

    /// Seed branch data in focused tests and screenshot sample mode.
    pub fn seed_branches_for_test(&mut self, branches: BranchList) {
        self.branches = Some(branches);
    }

    /// Seed one diff in focused tests and screenshot sample mode.
    pub fn seed_diff_for_test(&mut self, diff: FileDiff) {
        self.selected = Some((diff.path.clone(), diff.side));
        self.diffs.insert((diff.path.clone(), diff.side), diff);
    }

    /// Start staging one hunk, exactly as the diff view's Stage button does.
    pub fn request_stage_hunk(&mut self, hunk: HunkRef, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        self.send(
            port,
            RepoRequest::Stage {
                project,
                mutation: StageOp::StageHunk { hunk },
            },
        );
    }

    /// Begin file discard. No IPC is sent until the destructive action is confirmed.
    pub fn begin_discard_file(&mut self, path: impl Into<String>) {
        self.confirm_discard = Some(DiscardTarget::File(path.into()));
    }

    /// Whether a discard confirmation is visible.
    pub fn discard_confirmation_pending(&self) -> bool {
        self.confirm_discard.is_some()
    }

    /// Confirm the pending discard and send its repo mutation.
    pub fn confirm_discard(&mut self, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            self.confirm_discard = None;
            return;
        };
        let Some(target) = self.confirm_discard.clone() else {
            return;
        };
        let mutation = match target {
            DiscardTarget::File(path) => StageOp::DiscardFile { path },
            DiscardTarget::Hunk(hunk) => StageOp::DiscardHunk { hunk },
        };
        self.send(port, RepoRequest::Stage { project, mutation });
    }

    /// Populate the screenshot-only sample. This is sample data, never repository state.
    pub fn load_sample(&mut self) {
        self.project = Some(ProjectId(1));
        self.seed_branches_for_test(BranchList {
            current: Some("main".to_owned()),
            branches: vec!["main".to_owned(), "blog-pagination".to_owned()],
        });
        self.seed_status_for_test(RepoStatus {
            branch: Some("main".to_owned()),
            head: Some("0123456789abcdef".to_owned()),
            ahead: 0,
            behind: 0,
            entries: vec![
                StatusEntry {
                    path: "src/ui/Pager.tsx".to_owned(),
                    index: StatusState::Added,
                    worktree: StatusState::Unmodified,
                    orig_path: None,
                },
                StatusEntry {
                    path: "src/app/blog/page.tsx".to_owned(),
                    index: StatusState::Unmodified,
                    worktree: StatusState::Modified,
                    orig_path: None,
                },
                StatusEntry {
                    path: "src/lib/posts.ts".to_owned(),
                    index: StatusState::Unmodified,
                    worktree: StatusState::Modified,
                    orig_path: None,
                },
                StatusEntry {
                    path: "docs/pagination.md".to_owned(),
                    index: StatusState::Untracked,
                    worktree: StatusState::Untracked,
                    orig_path: None,
                },
            ],
        });
        self.seed_diff_for_test(FileDiff {
            path: "src/app/blog/page.tsx".to_owned(),
            side: DiffSide::Unstaged,
            binary: false,
            hunks: vec![Hunk {
                index: 0,
                header: "@@ -10,7 +10,8 @@".to_owned(),
                hash: "sample-hunk".to_owned(),
                lines: vec![
                    "@@ -10,7 +10,8 @@".to_owned(),
                    "       {posts.map(p => <PostCard key={p.slug} post={p} />)}\n".to_owned(),
                    "-      <Pager page={page} total={total} />\n".to_owned(),
                    "+      {/* hidden when there is a single page */}\n".to_owned(),
                    "+      {total > 1 && <Pager page={page} total={total} />}\n".to_owned(),
                    "     </main>\n".to_owned(),
                ],
            }],
        });
    }

    /// Service the polling refresh independently of panel visibility.
    pub fn poll(&mut self, port: &mut dyn AgentPort) {
        let poll_due = self
            .last_refresh
            .is_none_or(|instant| instant.elapsed() >= POLL_INTERVAL);
        if self.project.is_some() && (poll_due || self.refresh_requested) {
            self.refresh(port);
        }
    }

    /// Draw the panel inside the IDE's left sidebar.
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme, mut port: Option<&mut dyn AgentPort>) {
        if let Some(port) = port.as_deref_mut() {
            self.poll(port);
        }

        ui.spacing_mut().item_spacing = vec2(theme.space.s8, theme.space.s6);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Source control")
                    .font(font_semibold(theme.text.small))
                    .color(theme.colors.text),
            );
            if let Some(branch) = self.branch_label()
                && ui.button(format!("⑂ {branch}")).clicked()
            {
                self.branch_popup.open = !self.branch_popup.open;
            }
        });

        if self.branch_popup.open {
            let branches = self.branches.clone();
            if let Some(port) = port.as_deref_mut() {
                let actions =
                    show_branch_popup(ui, theme, &mut self.branch_popup, branches.as_ref());
                for action in actions {
                    self.apply_branch_action(action, port);
                }
            } else {
                let _ = show_branch_popup(ui, theme, &mut self.branch_popup, branches.as_ref());
            }
        }

        ui.add(
            egui::TextEdit::multiline(&mut self.commit_message)
                .hint_text("Commit message")
                .desired_width(f32::INFINITY)
                .desired_rows(3),
        );
        let can_commit = self.commit_enabled();
        let commit_clicked = ui
            .add_enabled(can_commit, egui::Button::new("Commit"))
            .clicked();
        if commit_clicked && let Some(port) = port.as_deref_mut() {
            self.commit(port);
        }

        if let Some(notice) = self.notice.clone() {
            let color = if self.error_notice {
                theme.colors.error
            } else {
                theme.colors.warn
            };
            egui::Frame::new()
                .fill(theme.colors.surface_2)
                .stroke(egui::Stroke::new(1.0, theme.colors.border_strong))
                .corner_radius(theme.radii.r6)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.label(RichText::new(notice).color(color).size(theme.text.small));
                });
        }

        self.show_discard_confirm(ui, theme, port.as_deref_mut());

        if self.project.is_none() {
            empty_state(ui, theme, "Open a folder to use source control");
            return;
        }
        if matches!(self.status_error, Some(RepoError::NotARepo)) {
            empty_state(ui, theme, "This folder isn't a git repository.");
            return;
        }
        if matches!(self.status_error, Some(RepoError::IndexLocked)) {
            empty_state(ui, theme, "Git index is locked by another process");
            return;
        }
        let Some(status) = self.status.clone() else {
            empty_state(ui, theme, "Loading repository…");
            return;
        };
        if status.entries.is_empty() {
            empty_state(ui, theme, "No changes");
            return;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            let groups = group_entries(&status.entries);
            let mut actions = Vec::new();
            self.show_group(
                ui,
                theme,
                "Staged",
                &groups.staged,
                DiffSide::Staged,
                &mut actions,
            );
            self.show_group(
                ui,
                theme,
                "Changes",
                &groups.changes,
                DiffSide::Unstaged,
                &mut actions,
            );
            self.show_group(
                ui,
                theme,
                "Untracked",
                &groups.untracked,
                DiffSide::Unstaged,
                &mut actions,
            );
            self.show_group(
                ui,
                theme,
                "Conflicts",
                &groups.conflicts,
                DiffSide::Unstaged,
                &mut actions,
            );
            if let Some(port) = port.as_deref_mut() {
                for action in actions {
                    self.apply_row_action(action, port);
                }
            }

            if let Some((path, side)) = self.selected.clone() {
                ui.add_space(theme.space.s8);
                ui.label(
                    RichText::new(format!("Diff · {path}"))
                        .font(font_medium(theme.text.small))
                        .color(theme.colors.text),
                );
                let key = (path.clone(), side);
                if let Some(diff) = self.diffs.get(&key).cloned() {
                    let actions = show_diff(ui, theme, &diff);
                    if let Some(port) = port {
                        for action in actions {
                            self.apply_diff_action(action, port);
                        }
                    }
                } else {
                    ui.label(
                        RichText::new("Loading diff…")
                            .color(theme.colors.text_muted)
                            .size(theme.text.small),
                    );
                }
            }
        });
    }

    fn send(&mut self, port: &mut dyn AgentPort, request: RepoRequest) -> PortCommandId {
        let id = port.repo(request.clone());
        self.pending.insert(id, request);
        id
    }

    fn handle_reply(
        &mut self,
        request: RepoRequest,
        result: &Result<RepoOutcome, RepoError>,
        port: &mut dyn AgentPort,
    ) {
        match result {
            Ok(RepoOutcome::Status(status)) => {
                self.status_error = None;
                self.status = Some(status.clone());
            }
            Ok(RepoOutcome::Branches(branches)) => self.branches = Some(branches.clone()),
            Ok(RepoOutcome::Diff(diff)) => {
                self.diffs
                    .insert((diff.path.clone(), diff.side), diff.clone());
            }
            Ok(RepoOutcome::Changed(_)) => {
                self.confirm_discard = None;
                self.notice = None;
                self.refresh(port);
            }
            Ok(RepoOutcome::Committed { .. }) => {
                self.commit_message.clear();
                self.notice = None;
                self.refresh(port);
            }
            Ok(RepoOutcome::BranchCreated | RepoOutcome::BranchSwitched) => {
                self.branch_popup.create.clear();
                self.branch_popup.open = false;
                self.notice = None;
                self.refresh(port);
            }
            Ok(RepoOutcome::Blob { .. }) => {}
            Err(error) => {
                if matches!(request, RepoRequest::Status { .. }) {
                    self.status_error = Some(error.clone());
                }
                self.set_error(repo_error_message(&request, error));
            }
        }
    }

    fn set_error(&mut self, message: String) {
        self.error_notice = true;
        self.notice = Some(message);
    }

    fn branch_label(&self) -> Option<String> {
        if let Some(branch) = self
            .status
            .as_ref()
            .and_then(|status| status.branch.as_ref())
        {
            return Some(branch.clone());
        }
        if let Some(head) = self.status.as_ref().and_then(|status| status.head.as_ref()) {
            return Some(format!("detached {}", &head[..head.len().min(7)]));
        }
        self.status.as_ref().map(|_| "no commits yet".to_owned())
    }

    fn commit(&mut self, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        let message = self.commit_message.trim().to_owned();
        if message.is_empty() {
            return;
        }
        self.send(port, RepoRequest::Commit { project, message });
    }

    fn apply_branch_action(&mut self, action: BranchAction, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        match action {
            BranchAction::Switch(name) => {
                self.send(port, RepoRequest::SwitchBranch { project, name });
            }
            BranchAction::Create(name) => {
                self.send(port, RepoRequest::CreateBranch { project, name });
            }
            BranchAction::Close => self.branch_popup.open = false,
        }
    }

    fn apply_row_action(&mut self, action: RowAction, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        match action {
            RowAction::Select { path, side } => {
                self.selected = Some((path.clone(), side));
                if !self.diffs.contains_key(&(path.clone(), side)) {
                    self.send(
                        port,
                        RepoRequest::Diff {
                            project,
                            path,
                            side,
                        },
                    );
                }
            }
            RowAction::StageFile(path) => {
                self.send(
                    port,
                    RepoRequest::Stage {
                        project,
                        mutation: StageOp::StageFile { path },
                    },
                );
            }
            RowAction::UnstageFile(path) => {
                self.send(
                    port,
                    RepoRequest::Stage {
                        project,
                        mutation: StageOp::UnstageFile { path },
                    },
                );
            }
            RowAction::DiscardFile(path) => self.begin_discard_file(path),
        }
    }

    fn apply_diff_action(&mut self, action: DiffAction, port: &mut dyn AgentPort) {
        let Some(project) = self.project else {
            return;
        };
        match action {
            DiffAction::Stage(hunk) => {
                let _ = self.send(
                    port,
                    RepoRequest::Stage {
                        project,
                        mutation: StageOp::StageHunk { hunk },
                    },
                );
            }
            DiffAction::Unstage(hunk) => {
                let _ = self.send(
                    port,
                    RepoRequest::Stage {
                        project,
                        mutation: StageOp::UnstageHunk { hunk },
                    },
                );
            }
            DiffAction::Discard(hunk) => {
                self.confirm_discard = Some(DiscardTarget::Hunk(hunk));
            }
        }
    }

    fn show_group(
        &self,
        ui: &mut Ui,
        theme: &Theme,
        title: &str,
        entries: &[StatusEntry],
        side: DiffSide,
        actions: &mut Vec<RowAction>,
    ) {
        if entries.is_empty() {
            return;
        }
        ui.label(
            RichText::new(format!("{title} {}", entries.len()))
                .font(font_medium(theme.text.meta))
                .color(theme.colors.text_muted),
        );
        for entry in entries {
            show_file_row(ui, theme, entry, side, actions);
        }
        ui.add_space(theme.space.s4);
    }

    fn show_discard_confirm(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        port: Option<&mut dyn AgentPort>,
    ) {
        let Some(target) = self.confirm_discard.clone() else {
            return;
        };
        let label = match &target {
            DiscardTarget::File(path) => format!("Discard changes in {path}?"),
            DiscardTarget::Hunk(hunk) => format!("Discard this hunk in {}?", hunk.path),
        };
        let mut confirm = false;
        let mut cancel = false;
        egui::Frame::new()
            .fill(theme.colors.surface_2)
            .stroke(egui::Stroke::new(1.0, theme.colors.border_strong))
            .corner_radius(theme.radii.r6)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(label)
                        .color(theme.colors.text)
                        .size(theme.text.small),
                );
                ui.label(
                    RichText::new("Forge keeps a hidden safety snapshot.")
                        .color(theme.colors.text_muted)
                        .size(theme.text.meta),
                );
                ui.horizontal(|ui| {
                    if ui.button("Discard").clicked() {
                        confirm = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm {
            if let Some(port) = port {
                self.confirm_discard(port);
            }
        } else if cancel {
            self.confirm_discard = None;
        }
    }
}

fn empty_state(ui: &mut Ui, theme: &Theme, message: &str) {
    ui.add_space(theme.space.s22);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(message)
                .color(theme.colors.text_muted)
                .size(theme.text.small),
        );
    });
}

fn state_mark(entry: &StatusEntry, staged_side: bool) -> (&'static str, StatusState) {
    let state = if staged_side {
        entry.index
    } else {
        entry.worktree
    };
    let letter = match state {
        StatusState::Added | StatusState::Untracked => "A",
        StatusState::Modified => "M",
        StatusState::Deleted => "D",
        StatusState::Renamed => "R",
        StatusState::Copied => "C",
        StatusState::Conflicted => "!",
        StatusState::Unmodified => "·",
    };
    (letter, state)
}

fn show_file_row(
    ui: &mut Ui,
    theme: &Theme,
    entry: &StatusEntry,
    side: DiffSide,
    actions: &mut Vec<RowAction>,
) {
    let staged_side = side == DiffSide::Staged;
    let (letter, state) = state_mark(entry, staged_side);
    let color = match state {
        StatusState::Added | StatusState::Untracked => theme.colors.ok,
        StatusState::Modified | StatusState::Renamed | StatusState::Copied => theme.colors.warn,
        StatusState::Deleted | StatusState::Conflicted => theme.colors.error,
        StatusState::Unmodified => theme.colors.text_muted,
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(theme.space.s4, 0.0);
        ui.label(RichText::new(letter).color(color).size(theme.text.small));
        let selected = ui.selectable_label(
            false,
            RichText::new(&entry.path)
                .color(theme.colors.text_2)
                .size(theme.text.small),
        );
        if selected.clicked() {
            actions.push(RowAction::Select {
                path: entry.path.clone(),
                side,
            });
        }
        if staged_side {
            if ui.small_button("−").on_hover_text("Unstage file").clicked() {
                actions.push(RowAction::UnstageFile(entry.path.clone()));
            }
        } else {
            if ui.small_button("+").on_hover_text("Stage file").clicked() {
                actions.push(RowAction::StageFile(entry.path.clone()));
            }
            if ui.small_button("↶").on_hover_text("Discard file").clicked() {
                actions.push(RowAction::DiscardFile(entry.path.clone()));
            }
        }
    });
}

fn repo_error_message(request: &RepoRequest, error: &RepoError) -> String {
    match error {
        RepoError::BusyProject => "Refused: an agent is running".to_owned(),
        RepoError::IndexLocked => "Git index is locked by another process".to_owned(),
        RepoError::NotARepo => "This folder isn't a git repository.".to_owned(),
        RepoError::Stale => "The diff changed; refresh and retry".to_owned(),
        RepoError::Refused(message) => match request {
            RepoRequest::SwitchBranch { .. } => format!("Branch switch refused: {message}"),
            RepoRequest::Commit { .. } => format!("Commit failed: {message}"),
            _ => format!("Git refused: {message}"),
        },
    }
}
