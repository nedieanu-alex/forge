//! Comment ratchet (D144): a crate's comment-line count may only go down. A lower count
//! rewrites `.comment-baseline.json`; a higher one fails. `SAFETY:` blocks are not counted.
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn comment_lines(text: &str) -> usize {
    let mut total = 0;
    let mut block: Vec<&str> = Vec::new();
    for line in text.lines().chain(std::iter::once("")) {
        if line.trim_start().starts_with("//") {
            block.push(line);
            continue;
        }
        if !block.iter().any(|l| l.contains("SAFETY:")) {
            total += block.len();
        }
        block.clear();
    }
    total
}

fn current_counts(root: &Path) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let crates = std::fs::read_dir(root.join("crates")).expect("read crates");
    for entry in crates.flatten() {
        let dir = entry.path();
        if !dir.join("Cargo.toml").is_file() {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&dir, &mut files);
        let lines = files
            .iter()
            .map(|f| comment_lines(&std::fs::read_to_string(f).expect("read source")))
            .sum();
        counts.insert(entry.file_name().to_string_lossy().into_owned(), lines);
    }
    counts
}

#[test]
fn comment_lines_never_grow_per_crate() {
    let root = workspace_root();
    let baseline_path = root.join(".comment-baseline.json");
    let baseline: BTreeMap<String, usize> = serde_json::from_str(
        &std::fs::read_to_string(&baseline_path).expect("read .comment-baseline.json"),
    )
    .expect("parse .comment-baseline.json");
    let current = current_counts(&root);

    let grown: Vec<String> = current
        .iter()
        .filter_map(|(name, &now)| match baseline.get(name) {
            Some(&was) if now <= was => None,
            Some(&was) => Some(format!("{name}: {was} -> {now}")),
            None if now == 0 => None,
            None => Some(format!("{name}: not in the baseline, has {now}")),
        })
        .collect();
    assert!(
        grown.is_empty(),
        "comment lines grew (apply the comment rule, see .claude/skills/delete-comment): {grown:?}"
    );

    if current != baseline {
        let text = serde_json::to_string_pretty(&current).expect("serialize baseline");
        std::fs::write(&baseline_path, text + "\n").expect("write .comment-baseline.json");
        eprintln!("comment baseline lowered: {}", baseline_path.display());
    }
}

#[test]
fn safety_blocks_and_code_are_not_counted() {
    let text =
        "/// doc\nfn a() {}\n// SAFETY: one call\n// still the same block\nunsafe {}\n//! m\n";
    assert_eq!(comment_lines(text), 2);
}
