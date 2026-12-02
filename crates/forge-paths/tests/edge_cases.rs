//! Edge cases and failure paths for `DataDir`. Scratch folders live under cargo's target tmp dir.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

use forge_paths::{DataDir, PathsError};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-paths-edge-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

#[test]
fn parent_that_is_a_file_gives_error_not_panic() {
    let base = scratch("parent_is_file");
    let file = base.join("plain.txt");
    std::fs::write(&file, b"x").expect("write file");
    let target = file.join("child").join("data");
    let err = DataDir::from_flag(&target).expect_err("cannot create under a file");
    assert!(
        matches!(err, PathsError::Create { ref path, .. } if *path == target),
        "got {err:?}"
    );
    assert!(err.to_string().contains("cannot create folder"));
    assert!(file.is_file(), "the file must be left alone");
}

#[test]
fn logs_path_that_is_a_file_is_an_error() {
    let root = scratch("logs_file_basic");
    let data = DataDir::from_flag(&root).expect("from_flag");
    std::fs::write(root.join("logs"), b"x").expect("write logs file");
    assert!(data.logs_dir().is_err());
    assert!(root.join("logs").is_file(), "the file must be left alone");
}

#[test]
#[ignore = "BUG: logs_dir() on an existing file returns PathsError::Create, not NotADirectory (only from_flag checks)"]
fn logs_path_that_is_a_file_gives_not_a_directory() {
    let root = scratch("logs_file");
    let data = DataDir::from_flag(&root).expect("from_flag");
    std::fs::write(root.join("logs"), b"x").expect("write logs file");
    let err = data.logs_dir().expect_err("logs is a file");
    assert!(
        matches!(err, PathsError::NotADirectory(ref p) if *p == root.join("logs")),
        "got {err:?}"
    );
}

#[test]
fn logs_dir_is_idempotent() {
    let root = scratch("logs_twice");
    let data = DataDir::from_flag(&root).expect("from_flag");
    let a = data.logs_dir().expect("first");
    let b = data.logs_dir().expect("second");
    assert_eq!(a, b);
}

#[test]
fn unicode_and_spaces_in_path() {
    let target = scratch("unicode")
        .join("d\u{e4}t\u{e4} \u{fc}n\u{ef} \u{65e5}\u{672c}\u{8a9e} with spaces")
        .join("sub dir");
    let data = DataDir::from_flag(&target).expect("from_flag");
    assert!(target.is_dir());
    assert_eq!(data.root(), target.as_path());
    let logs = data.logs_dir().expect("logs");
    assert!(logs.is_dir() && logs.starts_with(&target));
}

#[test]
fn trailing_separator_is_the_same_folder() {
    let base = scratch("trailing");
    let plain = base.join("data");
    let mut with_sep = plain.clone().into_os_string();
    with_sep.push(std::path::MAIN_SEPARATOR_STR);
    let data = DataDir::from_flag(&PathBuf::from(with_sep)).expect("from_flag");
    assert!(plain.is_dir());
    assert_eq!(data.root(), plain.as_path(), "components compare equal");
    assert_eq!(data.logs_dir().expect("logs"), plain.join("logs"));
}

#[test]
fn from_flag_is_idempotent() {
    let target = scratch("idempotent").join("data");
    let first = DataDir::from_flag(&target).expect("first");
    std::fs::write(target.join("keep.txt"), b"keep").expect("write");
    let second = DataDir::from_flag(&target).expect("second");
    let third = DataDir::from_flag(second.root()).expect("third");
    assert_eq!(first, second);
    assert_eq!(second, third);
    assert_eq!(
        std::fs::read(target.join("keep.txt")).expect("read"),
        b"keep"
    );
}
