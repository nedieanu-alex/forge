//! Line-level gutter diff marks computed with `similar`.

use std::collections::{BTreeMap, BTreeSet};

use similar::{DiffOp, TextDiff};

/// Origin/kind of one gutter mark. Agent and user marks are additions or modifications;
/// deletions are shown as the red notch regardless of origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GutterMark {
    /// Line introduced or changed by an agent and still present unchanged.
    Agent,
    /// Uncommitted user edit since the user/HEAD base or the agent checkpoint.
    User,
    /// Text present in a base is absent here; painted as a red notch.
    Deleted,
}

/// Gutter marks by zero-based line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GutterMarks {
    /// Marks keyed by zero-based line.
    pub lines: BTreeMap<usize, GutterMark>,
}

impl GutterMarks {
    /// Mark at a zero-based line.
    pub fn at(&self, line: usize) -> Option<GutterMark> {
        self.lines.get(&line).copied()
    }
}

fn current_line_count(text: &str) -> usize {
    text.lines().count().max(1)
}

fn mark_user_diff(base: &str, current: &str, out: &mut BTreeMap<usize, GutterMark>) {
    let diff = TextDiff::from_lines(base, current);
    let current_lines = current_line_count(current);
    for op in diff.ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for line in new_index..new_index + new_len {
                    out.insert(line, GutterMark::User);
                }
            }
            DiffOp::Delete { new_index, .. } => {
                out.insert(new_index.min(current_lines - 1), GutterMark::Deleted);
            }
            DiffOp::Replace {
                old_len,
                new_index,
                new_len,
                ..
            } => {
                for line in new_index..new_index + new_len {
                    out.insert(line, GutterMark::User);
                }
                if old_len > new_len {
                    out.insert(
                        (new_index + new_len).min(current_lines - 1),
                        GutterMark::Deleted,
                    );
                }
            }
        }
    }
}

fn changed_lines_in_new(base: &str, new: &str) -> BTreeSet<usize> {
    let diff = TextDiff::from_lines(base, new);
    let mut lines = BTreeSet::new();
    for op in diff.ops() {
        match *op {
            DiffOp::Insert {
                new_index, new_len, ..
            }
            | DiffOp::Replace {
                new_index, new_len, ..
            } => {
                for line in new_index..new_index + new_len {
                    lines.insert(line);
                }
            }
            DiffOp::Equal { .. } | DiffOp::Delete { .. } => {}
        }
    }
    lines
}

/// Compute origin-aware gutter marks.
///
/// `user_base` is the uncommitted base (eventually HEAD). `agent_base`, when present,
/// is the text immediately after the latest agent turn that touched this file. Lines
/// introduced or changed between those bases keep an agent mark while they survive
/// unchanged into `current`; edits made after the agent checkpoint become user marks.
/// Without an agent base this reduces to a user-base-to-current diff.
pub fn compute_gutter_marks(
    agent_base: Option<&str>,
    user_base: Option<&str>,
    current: &str,
) -> GutterMarks {
    let mut lines = BTreeMap::new();
    let Some(user_base) = user_base else {
        return GutterMarks { lines };
    };
    let Some(agent_base) = agent_base else {
        mark_user_diff(user_base, current, &mut lines);
        return GutterMarks { lines };
    };

    let agent_lines = changed_lines_in_new(user_base, agent_base);
    let diff = TextDiff::from_lines(agent_base, current);
    let current_lines = current_line_count(current);
    for op in diff.ops() {
        match *op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for offset in 0..len {
                    if agent_lines.contains(&(old_index + offset)) {
                        lines.insert(new_index + offset, GutterMark::Agent);
                    }
                }
            }
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for line in new_index..new_index + new_len {
                    lines.insert(line, GutterMark::User);
                }
            }
            DiffOp::Delete { new_index, .. } => {
                lines.insert(new_index.min(current_lines - 1), GutterMark::Deleted);
            }
            DiffOp::Replace {
                old_len,
                new_index,
                new_len,
                ..
            } => {
                for line in new_index..new_index + new_len {
                    lines.insert(line, GutterMark::User);
                }
                if old_len > new_len {
                    lines.insert(
                        (new_index + new_len).min(current_lines - 1),
                        GutterMark::Deleted,
                    );
                }
            }
        }
    }
    GutterMarks { lines }
}
