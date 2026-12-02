//! Integration tests for `DataDir`. Scratch folders live under cargo's target tmp dir.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

use forge_paths::{DataDir, PathsError};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-paths-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

#[test]
fn data_dir_creates_missing_folder() {
    let target = scratch("creates").join("a").join("b");
    assert!(!target.exists());
    let data = DataDir::from_flag(&target).expect("from_flag");
    assert!(target.is_dir());
    assert_eq!(data.root(), target.as_path());
}

#[test]
fn data_dir_rejects_file_path() {
    let file = scratch("rejects").join("plain.txt");
    std::fs::write(&file, b"x").expect("write file");
    let err = DataDir::from_flag(&file).expect_err("must reject");
    assert!(matches!(err, PathsError::NotADirectory(p) if p == file));
}

#[test]
fn relative_data_dir_becomes_absolute() {
    // nextest runs each test in its own process, so changing the cwd is safe, and nothing can be
    // left behind in the crate's source folder.
    std::env::set_current_dir(env!("CARGO_TARGET_TMPDIR")).expect("set cwd");
    let cwd = std::env::current_dir().expect("cwd");
    let rel = PathBuf::from("forge-paths-relative-test");
    let data = DataDir::from_flag(&rel).expect("from_flag");
    let root = data.root().to_path_buf();
    assert!(root.is_absolute());
    assert_eq!(root, cwd.join(&rel));
    let _ = std::fs::remove_dir(&root);
}

#[test]
fn logs_dir_is_inside_root() {
    let root = scratch("logs");
    let data = DataDir::from_flag(&root).expect("from_flag");
    let logs = data.logs_dir().expect("logs_dir");
    assert_eq!(logs, root.join("logs"));
    assert!(logs.is_dir());
    assert!(logs.starts_with(data.root()));
}
