#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use forge_core::SessionId;
use forge_git::{CheckpointRef, Checkpointer};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;

fn scratch(name: &str) -> PathBuf {
    #[cfg(windows)]
    let base = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("forge-git-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn repo(name: &str) -> PathBuf {
    let root = scratch(name).join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    root
}

fn commit_file(repo: &Path, name: &str, text: &str) {
    std::fs::write(repo.join(name), text).unwrap();
    git(repo, &["add", name]);
    git(repo, &["commit", "-m", "initial"]);
}

fn checkpointer(base: &Path) -> Checkpointer {
    let data = DataDir::from_flag(&base.join("data")).unwrap();
    let fence = ProcessFence::for_data_with(&data, &|_| None).unwrap();
    Checkpointer::new(fence, data.tmp_dir().unwrap().join("git-scratch")).unwrap()
}

fn ref_exists(repo: &Path, reference: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--verify", reference])
        .output()
        .unwrap()
        .status
        .success()
}

#[tokio::test]
async fn checkpoint_snapshot_leaves_user_index_and_head_untouched() {
    let repo = repo("snapshot-untouched");
    commit_file(&repo, "tracked.txt", "one");
    let head_before = git(&repo, &["rev-parse", "HEAD"]);
    let index_before = std::fs::read(repo.join(".git/index")).unwrap();
    std::fs::write(repo.join("tracked.txt"), "two").unwrap();
    std::fs::write(repo.join("new.txt"), "new").unwrap();

    let checkpoints = checkpointer(&repo);
    let checkpoint = checkpoints
        .snapshot(&repo, SessionId(7), 0)
        .await
        .unwrap()
        .expect("repo gets a checkpoint");

    assert_eq!(checkpoint, CheckpointRef::new(SessionId(7), 0));
    assert!(ref_exists(&repo, &checkpoint.name()));
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        std::fs::read(repo.join(".git/index")).unwrap(),
        index_before
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "two"
    );
}

#[tokio::test]
async fn rewind_restores_files_and_removes_added_ones() {
    let repo = repo("rewind-restores");
    commit_file(&repo, "tracked.txt", "one");
    let checkpoints = checkpointer(&repo);
    let checkpoint = checkpoints
        .snapshot(&repo, SessionId(3), 0)
        .await
        .unwrap()
        .unwrap();
    std::fs::write(repo.join("tracked.txt"), "two").unwrap();
    std::fs::create_dir_all(repo.join("added-dir")).unwrap();
    std::fs::write(repo.join("added-dir/added.txt"), "added").unwrap();

    let restored = checkpoints.restore(&repo, &checkpoint).await.unwrap();

    assert!(restored.restored >= 2, "{restored:?}");
    assert_eq!(
        std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "one"
    );
    assert!(!repo.join("added-dir/added.txt").exists());
}

#[tokio::test]
async fn rewind_keeps_tracked_ignored_files() {
    let repo = repo("rewind-tracked-ignored");
    std::fs::write(repo.join(".gitignore"), "dist/\n").unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-m", "ignore dist"]);
    std::fs::create_dir_all(repo.join("dist")).unwrap();
    std::fs::write(repo.join("dist/app.js"), "committed").unwrap();
    git(&repo, &["add", "-f", "dist/app.js"]);
    git(&repo, &["commit", "-m", "force add dist"]);
    std::fs::write(repo.join("dist/app.js"), "snapshot").unwrap();

    let checkpoints = checkpointer(&repo);
    let checkpoint = checkpoints
        .snapshot(&repo, SessionId(8), 0)
        .await
        .unwrap()
        .unwrap();
    let restored = checkpoints.restore(&repo, &checkpoint).await.unwrap();

    assert!(
        restored
            .pre_rewind_ref
            .starts_with("refs/forge/checkpoints/8/")
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("dist/app.js")).unwrap(),
        "snapshot"
    );
    assert_eq!(
        git(
            &repo,
            &["show", &format!("{}:dist/app.js", checkpoint.name())]
        ),
        "snapshot"
    );
}

#[tokio::test]
async fn rewind_takes_pre_rewind_ref() {
    let repo = repo("pre-rewind");
    commit_file(&repo, "tracked.txt", "one");
    let checkpoints = checkpointer(&repo);
    let checkpoint = checkpoints
        .snapshot(&repo, SessionId(4), 0)
        .await
        .unwrap()
        .unwrap();
    std::fs::write(repo.join("tracked.txt"), "two").unwrap();
    std::fs::write(repo.join("added.txt"), "added").unwrap();

    let restored = checkpoints.restore(&repo, &checkpoint).await.unwrap();

    assert!(
        restored
            .pre_rewind_ref
            .starts_with("refs/forge/checkpoints/4/pre-rewind-")
    );
    assert!(ref_exists(&repo, &restored.pre_rewind_ref));
    let added = git(
        &repo,
        &["show", &format!("{}:added.txt", restored.pre_rewind_ref)],
    );
    assert_eq!(added, "added");
}

#[tokio::test]
async fn delete_session_refs_removes_every_checkpoint_of_that_session_only() {
    let repo = repo("delete-refs");
    commit_file(&repo, "tracked.txt", "one");
    let checkpoints = checkpointer(&repo);
    for n in 0..3 {
        std::fs::write(repo.join("tracked.txt"), format!("v{n}")).unwrap();
        checkpoints.snapshot(&repo, SessionId(1), n).await.unwrap();
    }
    checkpoints.snapshot(&repo, SessionId(11), 0).await.unwrap();

    checkpoints
        .delete_session_refs(&repo, SessionId(1))
        .await
        .unwrap();

    let left = git(
        &repo,
        &["for-each-ref", "--format=%(refname)", "refs/forge/"],
    );
    assert_eq!(left, "refs/forge/checkpoints/11/0");
}

#[tokio::test]
async fn failed_ref_delete_removes_nothing() {
    let repo = repo("delete-refs-locked");
    commit_file(&repo, "tracked.txt", "one");
    let checkpoints = checkpointer(&repo);
    for n in 0..3 {
        std::fs::write(repo.join("tracked.txt"), format!("v{n}")).unwrap();
        checkpoints.snapshot(&repo, SessionId(5), n).await.unwrap();
    }
    let lock = repo.join(".git/refs/forge/checkpoints/5/2.lock");
    std::fs::write(&lock, "").unwrap();

    let result = checkpoints.delete_session_refs(&repo, SessionId(5)).await;
    std::fs::remove_file(&lock).unwrap();

    assert!(result.is_err());
    for n in 0..3 {
        assert!(ref_exists(&repo, &format!("refs/forge/checkpoints/5/{n}")));
    }
}

#[tokio::test]
async fn no_git_means_no_checkpoints() {
    let root = scratch("no-git");
    let folder = root.join("plain");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("file.txt"), "text").unwrap();
    let checkpoints = checkpointer(&root);

    assert_eq!(
        checkpoints
            .snapshot(&folder, SessionId(1), 0)
            .await
            .unwrap(),
        None
    );
    assert_eq!(checkpoints.branch(&folder).await, None);
    assert!(!folder.join(".git").exists());
}
