//! Source-control panel state and rendering.

mod branch_popup;
mod diff_view;
mod panel;

use forge_core::ipc_repo::{StatusEntry, StatusState};

pub use panel::ScmPanel;

/// Status entries grouped the way the source-control panel presents them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScmGroups {
    /// Paths with index changes.
    pub staged: Vec<StatusEntry>,
    /// Tracked paths with unstaged work-tree changes.
    pub changes: Vec<StatusEntry>,
    /// Untracked paths.
    pub untracked: Vec<StatusEntry>,
    /// Paths with unresolved conflicts.
    pub conflicts: Vec<StatusEntry>,
}

fn conflicted(entry: &StatusEntry) -> bool {
    entry.index == StatusState::Conflicted || entry.worktree == StatusState::Conflicted
}

fn untracked(entry: &StatusEntry) -> bool {
    entry.index == StatusState::Untracked || entry.worktree == StatusState::Untracked
}

fn staged(entry: &StatusEntry) -> bool {
    !matches!(
        entry.index,
        StatusState::Unmodified | StatusState::Untracked | StatusState::Conflicted
    )
}

fn changed(entry: &StatusEntry) -> bool {
    !matches!(
        entry.worktree,
        StatusState::Unmodified | StatusState::Untracked | StatusState::Conflicted
    )
}

/// Group porcelain entries into the panel's four sections. A file with both staged and
/// unstaged edits intentionally appears in both sections, once for each side of the index.
pub fn group_entries(entries: &[StatusEntry]) -> ScmGroups {
    let mut groups = ScmGroups::default();
    for entry in entries {
        if conflicted(entry) {
            groups.conflicts.push(entry.clone());
            continue;
        }
        if untracked(entry) {
            groups.untracked.push(entry.clone());
            continue;
        }
        if staged(entry) {
            groups.staged.push(entry.clone());
        }
        if changed(entry) {
            groups.changes.push(entry.clone());
        }
    }
    groups
}

/// Whether a porcelain entry contributes to the commitable index.
pub fn is_staged(entry: &StatusEntry) -> bool {
    !conflicted(entry) && staged(entry)
}
