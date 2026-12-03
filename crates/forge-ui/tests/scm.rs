#![allow(clippy::expect_used)]

use forge_core::ProjectId;
use forge_core::ipc_repo::{
    DiffSide, HunkRef, RepoError, RepoOutcome, RepoReply, RepoRequest, RepoStatus, StageOp,
    StatusEntry, StatusState,
};
use forge_ui::agent::{FakePort, PortCommandId, PortEvent, PortOperation, PortOutcome};
use forge_ui::ide::scm::{ScmPanel, group_entries};

fn entry(path: &str, index: StatusState, worktree: StatusState) -> StatusEntry {
    StatusEntry {
        path: path.to_owned(),
        index,
        worktree,
        orig_path: None,
    }
}

fn status(entries: Vec<StatusEntry>) -> RepoStatus {
    RepoStatus {
        branch: Some("main".to_owned()),
        head: Some("abc123".to_owned()),
        ahead: 0,
        behind: 0,
        entries,
    }
}

fn panel_with_project(port: &mut FakePort) -> ScmPanel {
    let mut panel = ScmPanel::default();
    panel.sync_project(Some(ProjectId(7)), port);
    panel
}

fn repo_event(request: RepoRequest, result: Result<RepoOutcome, RepoError>) -> PortEvent {
    PortEvent::Command {
        id: PortCommandId(900),
        operation: PortOperation::Repo,
        result: Ok(PortOutcome::Repo {
            request,
            reply: RepoReply { result },
        }),
    }
}

#[test]
fn scm_groups_files_by_state() {
    let groups = group_entries(&[
        entry("staged.rs", StatusState::Modified, StatusState::Unmodified),
        entry("both.rs", StatusState::Added, StatusState::Modified),
        entry("changed.rs", StatusState::Unmodified, StatusState::Modified),
        entry("new.rs", StatusState::Untracked, StatusState::Untracked),
        entry(
            "conflict.rs",
            StatusState::Conflicted,
            StatusState::Conflicted,
        ),
    ]);

    assert!(groups.staged.iter().any(|entry| entry.path == "staged.rs"));
    assert!(
        groups.staged.iter().any(|entry| entry.path == "both.rs"),
        "a file with both sides appears in Staged"
    );
    assert!(
        groups.changes.iter().any(|entry| entry.path == "both.rs"),
        "and again in Changes for its unstaged side"
    );
    assert!(
        groups
            .changes
            .iter()
            .any(|entry| entry.path == "changed.rs")
    );
    assert_eq!(groups.untracked[0].path, "new.rs");
    assert_eq!(groups.conflicts[0].path, "conflict.rs");
}

#[test]
fn stage_hunk_button_sends_repo_op() {
    let mut port = FakePort::new();
    let mut panel = panel_with_project(&mut port);
    let hunk = HunkRef {
        path: "src/lib.rs".to_owned(),
        side: DiffSide::Unstaged,
        hash: "abc".to_owned(),
    };

    panel.request_stage_hunk(hunk.clone(), &mut port);

    assert!(
        port.repo_requests().iter().any(|request| {
            matches!(
                request,
                RepoRequest::Stage {
                    mutation: StageOp::StageHunk { hunk: sent },
                    ..
                } if sent == &hunk
            )
        }),
        "the hunk button did not send StageHunk: {:?}",
        port.repo_requests()
    );
}

#[test]
fn commit_disabled_without_message_or_staged() {
    let mut port = FakePort::new();
    let mut panel = panel_with_project(&mut port);
    panel.seed_status_for_test(status(vec![entry(
        "changed.rs",
        StatusState::Unmodified,
        StatusState::Modified,
    )]));
    panel.set_commit_message("commit me");
    assert!(
        !panel.commit_enabled(),
        "an unstaged change must not enable Commit"
    );

    panel.seed_status_for_test(status(vec![entry(
        "staged.rs",
        StatusState::Modified,
        StatusState::Unmodified,
    )]));
    panel.set_commit_message("   ");
    assert!(
        !panel.commit_enabled(),
        "whitespace is not a commit message"
    );
    panel.set_commit_message("commit me");
    assert!(panel.commit_enabled());
}

#[test]
fn discard_requires_confirm() {
    let mut port = FakePort::new();
    let mut panel = panel_with_project(&mut port);
    let before = port.repo_requests().len();

    panel.begin_discard_file("src/lib.rs");

    assert!(panel.discard_confirmation_pending());
    assert_eq!(
        port.repo_requests().len(),
        before,
        "discard is destructive and must not hit IPC before confirmation"
    );

    panel.confirm_discard(&mut port);
    assert!(
        port.repo_requests().iter().any(|request| {
            matches!(
                request,
                RepoRequest::Stage {
                    mutation: StageOp::DiscardFile { path },
                    ..
                } if path == "src/lib.rs"
            )
        }),
        "confirmation did not send DiscardFile"
    );
}

#[test]
fn branch_switch_refusal_is_shown() {
    let mut port = FakePort::new();
    let mut panel = panel_with_project(&mut port);
    let request = RepoRequest::SwitchBranch {
        project: ProjectId(7),
        name: "other".to_owned(),
    };

    panel.apply_port_event(
        &repo_event(
            request,
            Err(RepoError::Refused(
                "working tree has uncommitted changes".to_owned(),
            )),
        ),
        &mut port,
    );

    assert_eq!(
        panel.notice(),
        Some("Branch switch refused: working tree has uncommitted changes")
    );
}
