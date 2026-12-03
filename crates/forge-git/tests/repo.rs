#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_core::ipc_repo::{DiffSide, HunkRef, StatusState};
use forge_git::{GitError, Repo};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    #[cfg(windows)]
    let base = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!(
        "forge-git-repo-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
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

fn git_in(dir: &Path, args: &[&str]) -> String {
    git(dir, args)
}

fn git_bytes(repo: &Path, args: &[&str]) -> Vec<u8> {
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
    out.stdout
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    let target_arg = target.to_string_lossy().replace('/', "\\");
    let link_arg = link.to_string_lossy().replace('/', "\\");
    let out = Command::new("cmd")
        .args(["/c", "mklink", "/J", &link_arg, &target_arg])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mklink: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

fn fixture_repo(name: &str) -> PathBuf {
    let root = scratch(name).join("repo");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    root
}

fn repo_api(repo: &Path) -> Repo {
    let data = DataDir::from_flag(&repo.parent().unwrap().join("data")).unwrap();
    let fence = ProcessFence::for_data_with(&data, &|_| None).unwrap();
    Repo::new(fence, data.tmp_dir().unwrap().join("git-scratch")).unwrap()
}

fn commit_file(repo: &Path, name: &str, text: &str) {
    std::fs::write(repo.join(name), text).unwrap();
    git(repo, &["add", name]);
    git(repo, &["commit", "-m", "initial"]);
}

fn numbered_repo(name: &str) -> PathBuf {
    let repo = fixture_repo(name);
    let mut text = String::new();
    for line in 1..=40 {
        text.push_str(&format!("line{line}\n"));
    }
    commit_file(&repo, "numbered.txt", &text);
    repo
}

fn change_three_hunks(repo: &Path) {
    let mut lines: Vec<String> = std::fs::read_to_string(repo.join("numbered.txt"))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    lines[1] = "line2 changed".into();
    lines[18] = "line19 changed".into();
    lines[36] = "line37 changed".into();
    std::fs::write(repo.join("numbered.txt"), format!("{}\n", lines.join("\n"))).unwrap();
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
async fn status_parses_all_kinds() {
    let root = scratch("status-kinds");
    let remote = root.join("origin.git");
    std::fs::create_dir_all(&remote).unwrap();
    git_in(&remote, &["init", "--bare", "-b", "main"]);
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-b", "main"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    commit_file(&repo, "tracked.txt", "base\n");
    commit_file(&repo, "renamed-from.txt", "rename\n");
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["push", "-u", "origin", "main"]);

    let other = root.join("other");
    git_in(
        &root,
        &["clone", remote.to_str().unwrap(), other.to_str().unwrap()],
    );
    std::fs::write(other.join("tracked.txt"), "upstream\n").unwrap();
    git(&other, &["add", "tracked.txt"]);
    git(&other, &["commit", "-m", "upstream"]);
    git(&other, &["push"]);
    git(&repo, &["fetch", "origin"]);
    std::fs::write(repo.join("tracked.txt"), "local\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "local"]);

    std::fs::write(repo.join("deleted.txt"), "delete\n").unwrap();
    git(&repo, &["add", "deleted.txt"]);
    git(&repo, &["commit", "-m", "delete base"]);
    std::fs::remove_file(repo.join("deleted.txt")).unwrap();
    git(&repo, &["mv", "renamed-from.txt", "renamed-to.txt"]);
    std::fs::write(repo.join("renamed-to.txt"), "rename changed more\n").unwrap();
    std::fs::write(repo.join("untracked.txt"), "new\n").unwrap();

    let api = repo_api(&repo);
    let status = api.status(&repo).await.unwrap();

    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.ahead, 2);
    assert_eq!(status.behind, 1);
    let renamed = status
        .entries
        .iter()
        .find(|entry| entry.path == "renamed-to.txt")
        .unwrap();
    assert_eq!(renamed.index, StatusState::Renamed);
    assert_eq!(renamed.worktree, StatusState::Modified);
    assert_eq!(renamed.orig_path.as_deref(), Some("renamed-from.txt"));
    let untracked = status
        .entries
        .iter()
        .find(|entry| entry.path == "untracked.txt")
        .unwrap();
    assert_eq!(untracked.worktree, StatusState::Untracked);
    let deleted = status
        .entries
        .iter()
        .find(|entry| entry.path == "deleted.txt")
        .unwrap();
    assert_eq!(deleted.worktree, StatusState::Deleted);

    let conflict = fixture_repo("status-conflict");
    commit_file(&conflict, "conflict.txt", "base\n");
    git(&conflict, &["switch", "-c", "side"]);
    std::fs::write(conflict.join("conflict.txt"), "side\n").unwrap();
    git(&conflict, &["add", "conflict.txt"]);
    git(&conflict, &["commit", "-m", "side"]);
    git(&conflict, &["switch", "main"]);
    std::fs::write(conflict.join("conflict.txt"), "main\n").unwrap();
    git(&conflict, &["add", "conflict.txt"]);
    git(&conflict, &["commit", "-m", "main"]);
    let merge = Command::new("git")
        .arg("-C")
        .arg(&conflict)
        .args(["merge", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let conflicted = api.status(&conflict).await.unwrap();
    assert!(
        conflicted
            .entries
            .iter()
            .any(|entry| entry.path == "conflict.txt" && entry.worktree == StatusState::Conflicted)
    );
}

#[tokio::test]
async fn diff_lists_hunks() {
    let repo = numbered_repo("diff-hunks");
    change_three_hunks(&repo);
    let api = repo_api(&repo);

    let diff = api
        .diff(&repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();

    assert_eq!(diff.hunks.len(), 3);
    assert!(diff.hunks.iter().all(|hunk| hunk.header.starts_with("@@ ")));
    assert!(
        diff.hunks
            .iter()
            .any(|hunk| hunk.lines.iter().any(|line| line == "+line19 changed\n"))
    );
    assert!(
        diff.hunks
            .windows(2)
            .all(|pair| pair[0].hash != pair[1].hash)
    );
}

async fn stage_middle_hunk(repo: &Path) -> (Repo, String) {
    change_three_hunks(repo);
    let api = repo_api(repo);
    let before = api
        .diff(repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    let hunk = HunkRef {
        path: "numbered.txt".into(),
        side: DiffSide::Unstaged,
        hash: before.hunks[1].hash.clone(),
    };
    api.stage_hunk(repo, &hunk).await.unwrap();
    (api, before.hunks[1].hash.clone())
}

#[tokio::test]
async fn stage_single_hunk() {
    let repo = numbered_repo("stage-one");
    let (api, _) = stage_middle_hunk(&repo).await;

    let unstaged = api
        .diff(&repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    let staged = api
        .diff(&repo, "numbered.txt", DiffSide::Staged)
        .await
        .unwrap();

    assert_eq!(unstaged.hunks.len(), 2);
    assert_eq!(staged.hunks.len(), 1);
    assert!(
        staged.hunks[0]
            .lines
            .iter()
            .any(|line| line == "+line19 changed\n")
    );
}

#[tokio::test]
async fn stage_hunk_with_user_noprefix_config() {
    let repo = numbered_repo("stage-noprefix-config");
    git(&repo, &["config", "diff.noprefix", "true"]);
    change_three_hunks(&repo);
    let api = repo_api(&repo);
    let before = api
        .diff(&repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    let hunk = HunkRef {
        path: "numbered.txt".into(),
        side: DiffSide::Unstaged,
        hash: before.hunks[1].hash.clone(),
    };

    api.stage_hunk(&repo, &hunk).await.unwrap();

    let staged = api
        .diff(&repo, "numbered.txt", DiffSide::Staged)
        .await
        .unwrap();
    assert_eq!(staged.hunks.len(), 1);
    assert!(
        staged.hunks[0]
            .lines
            .iter()
            .any(|line| line == "+line19 changed\n")
    );
}

#[tokio::test]
async fn stage_hunk_with_color_always_config() {
    let repo = numbered_repo("stage-color-config");
    git(&repo, &["config", "color.ui", "always"]);
    git(&repo, &["config", "color.diff", "always"]);
    change_three_hunks(&repo);
    let api = repo_api(&repo);
    let before = api
        .diff(&repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    let hunk = HunkRef {
        path: "numbered.txt".into(),
        side: DiffSide::Unstaged,
        hash: before.hunks[1].hash.clone(),
    };

    api.stage_hunk(&repo, &hunk).await.unwrap();

    let staged = api
        .diff(&repo, "numbered.txt", DiffSide::Staged)
        .await
        .unwrap();
    assert_eq!(staged.hunks.len(), 1);
}

#[tokio::test]
async fn stage_hunk_crlf_file() {
    let repo = fixture_repo("stage-crlf");
    commit_file(&repo, "crlf.txt", "one\r\ntwo\r\nthree\r\nfour\r\n");
    std::fs::write(
        repo.join("crlf.txt"),
        "one\r\ntwo changed\r\nthree\r\nfour\r\n",
    )
    .unwrap();
    let api = repo_api(&repo);
    let before = api
        .diff(&repo, "crlf.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    assert_eq!(before.hunks.len(), 1);
    assert!(
        before.hunks[0]
            .lines
            .iter()
            .any(|line| line == "+two changed\r\n")
    );
    let hunk = HunkRef {
        path: "crlf.txt".into(),
        side: DiffSide::Unstaged,
        hash: before.hunks[0].hash.clone(),
    };

    api.stage_hunk(&repo, &hunk).await.unwrap();

    assert_eq!(
        git_bytes(&repo, &["show", ":crlf.txt"]),
        b"one\r\ntwo changed\r\nthree\r\nfour\r\n".to_vec()
    );
}

#[tokio::test]
async fn stage_hunk_no_newline_at_eof() {
    let repo = fixture_repo("stage-no-newline");
    commit_file(&repo, "eof.txt", "one\ntwo");
    std::fs::write(repo.join("eof.txt"), "one\ntwo changed").unwrap();
    let api = repo_api(&repo);
    let before = api
        .diff(&repo, "eof.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    assert_eq!(before.hunks.len(), 1);
    assert!(
        before.hunks[0]
            .lines
            .iter()
            .any(|line| line.starts_with("\\ No newline at end of file"))
    );
    let hunk = HunkRef {
        path: "eof.txt".into(),
        side: DiffSide::Unstaged,
        hash: before.hunks[0].hash.clone(),
    };

    api.stage_hunk(&repo, &hunk).await.unwrap();

    assert_eq!(
        git_bytes(&repo, &["show", ":eof.txt"]),
        b"one\ntwo changed".to_vec()
    );
}

#[tokio::test]
async fn staging_hunks_works_on_fixture_repo() {
    let repo = numbered_repo("accept-hunks");
    let (api, _) = stage_middle_hunk(&repo).await;
    let oid = api.commit(&repo, "stage the middle hunk").await.unwrap();

    assert_eq!(oid.len(), 40);
    assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "");
    assert!(
        git(&repo, &["show", "HEAD:numbered.txt"]).contains("line19 changed"),
        "the staged hunk is in the commit"
    );
    assert!(
        !git(&repo, &["show", "HEAD:numbered.txt"]).contains("line2 changed"),
        "the unstaged hunks are not in the commit"
    );
}

#[tokio::test]
async fn unstage_single_hunk() {
    let repo = numbered_repo("unstage-one");
    change_three_hunks(&repo);
    let api = repo_api(&repo);
    api.stage_file(&repo, "numbered.txt").await.unwrap();
    let staged = api
        .diff(&repo, "numbered.txt", DiffSide::Staged)
        .await
        .unwrap();
    let hunk = HunkRef {
        path: "numbered.txt".into(),
        side: DiffSide::Staged,
        hash: staged.hunks[1].hash.clone(),
    };

    api.unstage_hunk(&repo, &hunk).await.unwrap();

    let staged_after = api
        .diff(&repo, "numbered.txt", DiffSide::Staged)
        .await
        .unwrap();
    let unstaged_after = api
        .diff(&repo, "numbered.txt", DiffSide::Unstaged)
        .await
        .unwrap();
    assert_eq!(staged_after.hunks.len(), 2);
    assert_eq!(unstaged_after.hunks.len(), 1);
    assert!(
        unstaged_after.hunks[0]
            .lines
            .iter()
            .any(|line| line == "+line19 changed\n")
    );
}

#[tokio::test]
async fn discard_takes_safety_snapshot() {
    let repo = numbered_repo("discard-safety");
    change_three_hunks(&repo);
    let api = repo_api(&repo);

    let outcome = api.discard_file(&repo, "numbered.txt").await.unwrap();

    let reference = outcome.safety_ref.unwrap();
    assert!(reference.starts_with("refs/forge/discards/"));
    assert!(ref_exists(&repo, &reference));
    assert!(
        git(&repo, &["show", &format!("{reference}:numbered.txt")]).contains("line19 changed"),
        "the safety ref keeps the discarded work"
    );
    assert!(
        !std::fs::read_to_string(repo.join("numbered.txt"))
            .unwrap()
            .contains("changed")
    );
}

#[tokio::test]
async fn discard_glob_named_file_touches_only_that_file() {
    let repo = fixture_repo("discard-glob-name");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    for name in ["[id].rs", "i.rs", "d.rs"] {
        std::fs::write(repo.join("src").join(name), "base\n").unwrap();
    }
    git(
        &repo,
        &[
            "--literal-pathspecs",
            "add",
            "src/[id].rs",
            "src/i.rs",
            "src/d.rs",
        ],
    );
    git(&repo, &["commit", "-m", "glob names"]);
    for name in ["[id].rs", "i.rs", "d.rs"] {
        std::fs::write(repo.join("src").join(name), "changed\n").unwrap();
    }
    let api = repo_api(&repo);

    api.discard_file(&repo, "src/[id].rs").await.unwrap();

    assert_eq!(
        std::fs::read_to_string(repo.join("src").join("[id].rs")).unwrap(),
        "base\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("src").join("i.rs")).unwrap(),
        "changed\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("src").join("d.rs")).unwrap(),
        "changed\n"
    );
}

#[tokio::test]
async fn discard_refuses_symlinked_parent() {
    let repo = fixture_repo("discard-symlink-parent");
    commit_file(&repo, "base.txt", "base\n");
    let outside = repo.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("target.txt"), "outside\n").unwrap();
    link_dir(&outside, &repo.join("link"));
    let api = repo_api(&repo);

    let err = api
        .discard_file(&repo, "link/target.txt")
        .await
        .unwrap_err();

    assert!(matches!(err, GitError::UnsafePath(_)), "{err:?}");
    assert_eq!(
        std::fs::read_to_string(outside.join("target.txt")).unwrap(),
        "outside\n"
    );
}

#[tokio::test]
async fn discard_snapshot_includes_untracked() {
    let repo = fixture_repo("discard-untracked-snapshot");
    commit_file(&repo, "base.txt", "base\n");
    std::fs::write(repo.join("untracked.txt"), "new work\n").unwrap();
    let api = repo_api(&repo);

    let outcome = api.discard_file(&repo, "untracked.txt").await.unwrap();

    let reference = outcome.safety_ref.unwrap();
    assert!(ref_exists(&repo, &reference));
    assert_eq!(
        git(&repo, &["show", &format!("{reference}:untracked.txt")]),
        "new work"
    );
    assert!(!repo.join("untracked.txt").exists());
}

#[tokio::test]
async fn commit_refuses_empty_message() {
    let repo = numbered_repo("empty-commit");
    change_three_hunks(&repo);
    let api = repo_api(&repo);
    api.stage_file(&repo, "numbered.txt").await.unwrap();
    let before = git(&repo, &["rev-parse", "HEAD"]);

    let err = api.commit(&repo, "  \n").await.unwrap_err();

    assert!(matches!(err, GitError::EmptyCommitMessage));
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), before);
}

#[tokio::test]
async fn branch_create_and_switch_refuses_dirty() {
    let repo = numbered_repo("branch-dirty");
    let api = repo_api(&repo);
    api.create_branch(&repo, "feature/test").await.unwrap();
    let branches = api.branches(&repo).await.unwrap();
    assert!(branches.branches.iter().any(|name| name == "feature/test"));
    change_three_hunks(&repo);

    let err = api.switch_branch(&repo, "feature/test").await.unwrap_err();

    assert!(matches!(err, GitError::DirtyTree));
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");
    std::fs::write(
        repo.join("numbered.txt"),
        (1..=40)
            .map(|line| format!("line{line}\n"))
            .collect::<String>(),
    )
    .unwrap();
    api.switch_branch(&repo, "feature/test").await.unwrap();
    assert_eq!(git(&repo, &["branch", "--show-current"]), "feature/test");
}
