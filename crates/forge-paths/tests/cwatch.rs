//! Tests for the C: / home watch, on temp folders.
#![allow(clippy::expect_used)]

use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use forge_paths::cwatch::{ChangeKind, Noise, WatchRoot, WatchRoots, snapshot};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-cwatch-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch");
    dir
}

fn roots(path: &Path, depth: u8) -> WatchRoots {
    WatchRoots::new(vec![WatchRoot {
        path: path.to_path_buf(),
        depth,
    }])
}

fn set_mtime(path: &Path, when: SystemTime) {
    let file = File::options().write(true).open(path).expect("open");
    file.set_times(FileTimes::new().set_modified(when))
        .expect("set mtime");
}

#[test]
fn cwatch_reports_created_modified_and_removed() {
    let root = scratch("basic");
    fs::write(root.join("keep.txt"), "a").expect("keep");
    fs::write(root.join("change.txt"), "a").expect("change");
    fs::write(root.join("gone.txt"), "a").expect("gone");
    let watch = roots(&root, 1);
    let before = snapshot(&watch);

    fs::write(root.join("new.txt"), "a").expect("new");
    fs::remove_file(root.join("gone.txt")).expect("remove");
    set_mtime(
        &root.join("change.txt"),
        SystemTime::now() + Duration::from_secs(3600),
    );
    let after = snapshot(&watch);
    let changes = before.diff(&after, &Noise::default());
    let find = |name: &str| {
        changes
            .iter()
            .find(|c| c.path == root.join(name))
            .map(|c| c.kind)
    };
    assert_eq!(find("new.txt"), Some(ChangeKind::Created));
    assert_eq!(find("gone.txt"), Some(ChangeKind::Removed));
    assert_eq!(find("change.txt"), Some(ChangeKind::Modified));
    assert_eq!(find("keep.txt"), None);
    assert_eq!(changes.len(), 3);
}

#[test]
fn cwatch_unchanged_is_empty() {
    let root = scratch("same");
    fs::write(root.join("a.txt"), "a").expect("a");
    fs::create_dir_all(root.join("d")).expect("d");
    let watch = roots(&root, 2);
    let first = snapshot(&watch);
    let second = snapshot(&watch);
    assert_eq!(first.len(), 2);
    assert!(first.diff(&second, &Noise::default()).is_empty());
}

#[test]
fn cwatch_noise_is_filtered() {
    let root = scratch("noise");
    let before = snapshot(&roots(&root, 1));
    fs::write(root.join("D3DSCache-x"), "a").expect("noise");
    fs::write(root.join("real-install"), "a").expect("real");
    let after = snapshot(&roots(&root, 1));
    let text = format!("{}\\D3DSCache*\tgpu cache\tdriver\n", root.display());
    let noise = Noise::parse_with(&text, &|_| None);
    let changes = before.diff(&after, &noise);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, root.join("real-install"));
}

#[test]
fn cwatch_noise_modes() {
    let noise = Noise::parse_with(
        "/x/a*\tr\to\tchanged-only\n/x/b*\tr\to\tpresent-only\n/x/c*\tr\to\n# comment\n\n~/y\tr\to\n%NOPE%/z\tr\to\n",
        &|_| None,
    );
    let p = |s: &str| PathBuf::from(s);
    assert!(noise.is_noise(&p("/x/abc"), ChangeKind::Modified));
    assert!(!noise.is_noise(&p("/x/abc"), ChangeKind::Created));
    assert!(!noise.is_noise(&p("/x/bcd"), ChangeKind::Modified));
    assert!(noise.is_noise(&p("/X\\CCC"), ChangeKind::Removed));
    // Pattern with an unset variable is dropped, not matched literally.
    assert!(!noise.is_noise(&p("%NOPE%/z"), ChangeKind::Created));
}

#[test]
fn cwatch_builtin_noise_matches_gpu_cache_when_variable_is_set() {
    let noise = Noise::parse_with(include_str!("../src/cwatch_noise.txt"), &|n| {
        (n == "LocalAppData").then(|| r"C:\Users\x\AppData\Local".to_string())
    });
    assert!(noise.is_noise(
        Path::new(r"C:\Users\x\AppData\Local\NVIDIA\DXCache"),
        ChangeKind::Created
    ));
    assert!(noise.is_noise(
        Path::new(r"C:\Users\x\AppData\Local\IconCache.db"),
        ChangeKind::Modified
    ));
    assert!(!noise.is_noise(
        Path::new(r"C:\Users\x\AppData\Local\SomeTool"),
        ChangeKind::Created
    ));
}

#[test]
fn cwatch_excluded_subtree_is_ignored() {
    let root = scratch("exclude");
    fs::create_dir_all(root.join("forge-data")).expect("data");
    let watch = roots(&root, 3).excluding([root.join("forge-data")]);
    let before = snapshot(&watch);
    fs::write(root.join("forge-data").join("x.db"), "a").expect("in data");
    fs::write(root.join("other.txt"), "a").expect("other");
    let after = snapshot(&watch);
    let changes = before.diff(&after, &Noise::default());
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, root.join("other.txt"));
}

#[test]
fn cwatch_missing_root_is_ok() {
    let root = scratch("missing");
    let snap = snapshot(&roots(&root.join("nope"), 2));
    assert!(snap.is_empty());
    assert_eq!(snap.skipped(), 0);
}

#[test]
fn cwatch_depth_is_respected() {
    let root = scratch("depth");
    fs::create_dir_all(root.join("a").join("b")).expect("dirs");
    fs::write(root.join("a").join("b").join("deep.txt"), "x").expect("deep");
    assert_eq!(snapshot(&roots(&root, 1)).len(), 1); // a
    assert_eq!(snapshot(&roots(&root, 2)).len(), 2); // a, a/b
    assert_eq!(snapshot(&roots(&root, 3)).len(), 3); // + deep.txt
    assert_eq!(snapshot(&roots(&root, 0)).len(), 0);
}

#[test]
fn cwatch_unreadable_root_is_counted_not_fatal() {
    let root = scratch("unreadable");
    // A file used as a root cannot be listed: counted, not an error.
    let file = root.join("file.txt");
    fs::write(&file, "x").expect("file");
    let snap = snapshot(&roots(&file, 1));
    assert!(snap.is_empty());
    assert_eq!(snap.skipped(), 1);
}
