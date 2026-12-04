use similar::{Algorithm, DiffOp, capture_diff_slices};

use super::mark::DriveContext;
use super::refs::Refs;
use super::snapshot::{SnapshotArgs, snapshot};
use super::tree::Tree;

pub const MAX_CHANGES: usize = 12;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    pub changes: Vec<String>,
    pub more: u32,
}

pub fn render(tree: &Tree, dctx: &DriveContext) -> Vec<String> {
    let args = SnapshotArgs {
        max_bytes: usize::MAX,
        ..SnapshotArgs::default()
    };
    let Ok((text, _)) = snapshot(tree, dctx, &mut Refs::new(), &args) else {
        return Vec::new();
    };
    text.lines().skip(1).map(strip_ref).collect()
}

fn strip_ref(line: &str) -> String {
    match line.rsplit_once(" [n") {
        Some((head, tail))
            if tail.strip_suffix(']').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }) =>
        {
            head.to_owned()
        }
        _ => line.to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sign {
    Added,
    Removed,
    Changed,
}

struct Change {
    sign: Sign,
    indent: usize,
    text: String,
    inside: usize,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

pub fn diff(before: &[String], after: &[String]) -> Diff {
    let mut raw: Vec<(Sign, &str, Option<&str>)> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, before, after) {
        match op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => raw.extend(
                before[old_index..old_index + old_len]
                    .iter()
                    .map(|line| (Sign::Removed, line.as_str(), None)),
            ),
            DiffOp::Insert {
                new_index, new_len, ..
            } => raw.extend(
                after[new_index..new_index + new_len]
                    .iter()
                    .map(|line| (Sign::Added, line.as_str(), None)),
            ),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let old = &before[old_index..old_index + old_len];
                let new = &after[new_index..new_index + new_len];
                let paired = old_len.min(new_len);
                for (was, now) in old.iter().zip(new).take(paired) {
                    if indent(was) == indent(now) {
                        raw.push((Sign::Changed, now.as_str(), Some(was.as_str())));
                    } else {
                        raw.push((Sign::Removed, was.as_str(), None));
                        raw.push((Sign::Added, now.as_str(), None));
                    }
                }
                raw.extend(
                    old[paired..]
                        .iter()
                        .map(|line| (Sign::Removed, line.as_str(), None)),
                );
                raw.extend(
                    new[paired..]
                        .iter()
                        .map(|line| (Sign::Added, line.as_str(), None)),
                );
            }
        }
    }

    let mut folded: Vec<Change> = Vec::new();
    for (sign, line, was) in raw {
        let depth = indent(line);
        if let Some(head) = folded.last_mut()
            && head.sign == sign
            && sign != Sign::Changed
            && depth > head.indent
        {
            head.inside += 1;
            continue;
        }
        let text = match was {
            Some(was) => format!("~ {} (was: {})", line.trim(), was.trim()),
            None => {
                let mark = if sign == Sign::Added { '+' } else { '-' };
                format!("{mark} {}", line.trim())
            }
        };
        folded.push(Change {
            sign,
            indent: depth,
            text,
            inside: 0,
        });
    }

    let total = folded.len();
    let changes = folded
        .into_iter()
        .take(MAX_CHANGES)
        .map(|change| match change.inside {
            0 => change.text,
            n => format!("{} (+{n} inside)", change.text),
        })
        .collect();
    Diff {
        changes,
        more: u32::try_from(total.saturating_sub(MAX_CHANGES)).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn strip_ref_drops_only_short_refs() {
        assert_eq!(strip_ref("  button \"Plain\" [n12]"), "  button \"Plain\"");
        assert_eq!(
            strip_ref("  button \"Send\" [composer.send]"),
            "  button \"Send\" [composer.send]"
        );
        assert_eq!(strip_ref("  text \"[nope]\""), "  text \"[nope]\"");
    }

    #[test]
    fn removed_region_folds_its_children() {
        let before = lines(&[
            "  title_bar",
            "    button \"Left\" [title.layout.left]",
            "  sessions",
            "    row \"A\" [session.row:1]",
            "    row \"B\" [session.row:2]",
            "  composer",
        ]);
        let after = lines(&[
            "  title_bar",
            "    button \"Left\" selected [title.layout.left]",
            "  composer",
        ]);
        let diff = diff(&before, &after);
        assert_eq!(
            diff.changes,
            vec![
                "~ button \"Left\" selected [title.layout.left] (was: button \"Left\" [title.layout.left])",
                "- sessions (+2 inside)",
            ]
        );
        assert_eq!(diff.more, 0);
    }

    #[test]
    fn changes_are_capped() {
        let before = lines(&["  a"]);
        let after: Vec<String> = (0..20).map(|i| format!("  text \"{i}\"")).collect();
        let diff = diff(&before, &after);
        assert_eq!(diff.changes.len(), MAX_CHANGES);
        assert!(diff.more >= 20 - MAX_CHANGES as u32, "{}", diff.more);
    }
}
