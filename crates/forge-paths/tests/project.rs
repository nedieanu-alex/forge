//! Tests for the project `.forge/` layout.
#![allow(clippy::expect_used)]

use std::path::PathBuf;

use forge_paths::PathsError;
use forge_paths::project::ProjectDirs;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-project-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch");
    dir
}

#[test]
fn ensure_creates_every_folder_and_gitignore() {
    let root = scratch("ensure");
    let project = ProjectDirs::open(&root).expect("open");
    project.ensure().expect("ensure");
    for dir in [
        project.tools(),
        project.cache(),
        project.tmp(),
        project.browser(),
        project.android(),
        project.index(),
    ] {
        assert!(dir.is_dir(), "{} missing", dir.display());
        assert!(dir.starts_with(root.join(".forge")));
    }
    let ignore = std::fs::read_to_string(project.forge_dir().join(".gitignore")).expect("ignore");
    assert_eq!(ignore.trim(), "*");
    assert!(
        !root.join(".gitignore").exists(),
        "project .gitignore must not be touched"
    );
}

#[test]
fn ensure_excludes_forge_from_a_git_project_once() {
    let root = scratch("git-exclude");
    std::fs::create_dir_all(root.join(".git")).expect("git dir");
    let project = ProjectDirs::open(&root).expect("open");
    project.ensure().expect("first");
    project.ensure().expect("second");
    let exclude = std::fs::read_to_string(root.join(".git/info/exclude")).expect("exclude");
    assert_eq!(
        exclude.lines().filter(|line| *line == "/.forge/").count(),
        1
    );
}

#[test]
fn ensure_excludes_forge_through_a_linked_worktree_gitfile() {
    let root = scratch("linked-worktree");
    let main = root.join("main");
    let worktree = root.join("wt");
    let gitdir = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&gitdir).expect("worktree gitdir");
    std::fs::create_dir_all(&worktree).expect("worktree");
    std::fs::write(gitdir.join("commondir"), "../..").expect("commondir");
    std::fs::write(worktree.join(".git"), "gitdir: ../main/.git/worktrees/wt").expect("gitfile");

    ProjectDirs::open(&worktree)
        .expect("open")
        .ensure()
        .expect("ensure");

    let exclude = std::fs::read_to_string(main.join(".git/info/exclude")).expect("exclude");
    assert!(exclude.lines().any(|line| line == "/.forge/"));
}

#[test]
fn ensure_is_idempotent_and_keeps_a_custom_gitignore() {
    let root = scratch("idem");
    let project = ProjectDirs::open(&root).expect("open");
    project.ensure().expect("first");
    let ignore = project.forge_dir().join(".gitignore");
    std::fs::write(&ignore, "custom\n").expect("write");
    std::fs::write(project.tmp().join("keep.txt"), "x").expect("file");
    project.ensure().expect("second");
    assert_eq!(std::fs::read_to_string(&ignore).expect("read"), "custom\n");
    assert!(project.tmp().join("keep.txt").is_file());
}

#[test]
fn open_refuses_a_file_or_missing_folder() {
    let root = scratch("refuse");
    let file = root.join("file.txt");
    std::fs::write(&file, "x").expect("file");
    assert!(matches!(
        ProjectDirs::open(&file),
        Err(PathsError::NotADirectory(_))
    ));
    assert!(matches!(
        ProjectDirs::open(&root.join("missing")),
        Err(PathsError::NotADirectory(_))
    ));
}

#[test]
fn ensure_refuses_when_forge_is_a_file() {
    let root = scratch("forge-file");
    std::fs::write(root.join(".forge"), "x").expect("file");
    let project = ProjectDirs::open(&root).expect("open");
    assert!(matches!(
        project.ensure(),
        Err(PathsError::NotADirectory(_))
    ));
}
