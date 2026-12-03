#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use forge_git::{
    AddOutcome, EscapeAudit, FinalizeOutcome, GitError, MergeResult, Numstat, Worktrees, merge_head,
};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;

fn scratch(name: &str) -> PathBuf {
    #[cfg(windows)]
    let base = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!("forge-git-hydra-{name}-{}", std::process::id()));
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
    git(&root, &["config", "core.autocrlf", "false"]);
    std::fs::write(root.join("tracked.txt"), "one\n").unwrap();
    git(&root, &["add", "tracked.txt"]);
    git(&root, &["commit", "-m", "initial"]);
    root
}

fn git_api(repo: &Path) -> Worktrees {
    let data = DataDir::from_flag(&repo.parent().unwrap().join("data")).unwrap();
    let fence = ProcessFence::for_data_with(&data, &|_| None).unwrap();
    Worktrees::new(fence, data.tmp_dir().unwrap().join("git-scratch")).unwrap()
}

fn head_path(repo: &Path, slug: &str) -> PathBuf {
    repo.join(".forge").join("worktrees").join(slug)
}

fn branch(slug: &str) -> String {
    format!("forge/head/lead-{slug}")
}

async fn add_head(repo: &Path, git_api: &Worktrees, slug: &str) -> (PathBuf, String) {
    let path = head_path(repo, slug);
    let branch = branch(slug);
    let added = git_api.add(repo, &path, &branch).await.unwrap();
    assert!(matches!(added, AddOutcome::Added(_)));
    (path, branch)
}

fn commit_all(repo: &Path, message: &str) {
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", message]);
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
async fn worktree_add_is_inside_project_and_excluded() {
    let repo = repo("add-excluded");
    let api = git_api(&repo);
    let path = head_path(&repo, "h1-worker");
    let branch = branch("h1-worker");

    let added = api.add(&repo, &path, &branch).await.unwrap();

    assert!(matches!(added, AddOutcome::Added(_)));
    assert!(path.starts_with(&repo));
    assert!(path.join("tracked.txt").exists());
    assert_eq!(git(&path, &["branch", "--show-current"]), branch);
    let exclude = std::fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert!(exclude.lines().any(|line| line == "/.forge/"));

    let again = api.add(&repo, &path, &branch).await.unwrap();
    assert!(matches!(again, AddOutcome::Reused(_)));
}

#[tokio::test]
async fn finalize_commits_leftovers() {
    let repo = repo("finalize-leftovers");
    let api = git_api(&repo);
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("tracked.txt"), "two\n").unwrap();
    std::fs::write(worktree.join("new.txt"), "new\n").unwrap();
    assert_eq!(
        api.numstat(&worktree).await.unwrap(),
        Numstat {
            added: 1,
            removed: 1
        }
    );

    let first = api
        .finalize_commit(&worktree, "forge: head h1-worker turn 1")
        .await
        .unwrap();

    assert!(matches!(first, FinalizeOutcome::Committed(_)));
    assert_eq!(git(&worktree, &["status", "--porcelain"]), "");
    assert_eq!(git(&worktree, &["show", "HEAD:new.txt"]), "new");
    assert!(matches!(
        api.finalize_commit(&worktree, "forge: head h1-worker turn 2")
            .await
            .unwrap(),
        FinalizeOutcome::Clean
    ));
}

#[tokio::test]
async fn merge_lands_head_changes_uncommitted() {
    let repo = repo("merge-uncommitted");
    let api = git_api(&repo);
    let head_before = git(&repo, &["rev-parse", "HEAD"]);
    let index_before = std::fs::read(repo.join(".git/index")).unwrap();
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("tracked.txt"), "two\n").unwrap();
    api.finalize_commit(&worktree, "head work").await.unwrap();
    let tip = api.tip(&worktree).await.unwrap();

    let merged = merge_head(&api, &repo, &tip, None).await.unwrap();

    assert!(matches!(merged, MergeResult::Merged(_)));
    assert_eq!(
        std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "two\n"
    );
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        std::fs::read(repo.join(".git/index")).unwrap(),
        index_before
    );
    assert_eq!(git(&repo, &["diff", "--name-only"]), "tracked.txt");
}

#[tokio::test]
async fn merge_works_after_head_merged_main() {
    let repo = repo("merge-after-main");
    let api = git_api(&repo);
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(repo.join("tracked.txt"), "main\n").unwrap();
    commit_all(&repo, "main advances");
    git(&worktree, &["merge", "-m", "merge main", "main"]);
    std::fs::write(worktree.join("feature.txt"), "feature\n").unwrap();
    commit_all(&worktree, "head feature");
    let tip = api.tip(&worktree).await.unwrap();

    let merged = merge_head(&api, &repo, &tip, None).await.unwrap();

    assert!(matches!(merged, MergeResult::Merged(_)));
    assert_eq!(
        std::fs::read_to_string(repo.join("feature.txt")).unwrap(),
        "feature\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "main\n"
    );
    assert_eq!(git(&repo, &["status", "--porcelain"]), "?? feature.txt");
}

#[tokio::test]
async fn merge_conflict_refuses_and_leaves_checkout_untouched() {
    let repo = repo("merge-conflict");
    let api = git_api(&repo);
    let index_before = std::fs::read(repo.join(".git/index")).unwrap();
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("tracked.txt"), "two\n").unwrap();
    api.finalize_commit(&worktree, "head work").await.unwrap();
    let tip = api.tip(&worktree).await.unwrap();
    std::fs::write(repo.join("tracked.txt"), "local\n").unwrap();

    let merged = merge_head(&api, &repo, &tip, None).await.unwrap();

    match merged {
        MergeResult::Conflict { files } => assert_eq!(files, vec!["tracked.txt"]),
        other => panic!("expected conflict, got {other:?}"),
    }
    assert_eq!(
        std::fs::read_to_string(repo.join("tracked.txt")).unwrap(),
        "local\n"
    );
    assert_eq!(
        std::fs::read(repo.join(".git/index")).unwrap(),
        index_before
    );
}

#[tokio::test]
async fn repeat_merge_applies_only_new_commits() {
    let repo = repo("repeat-merge");
    let api = git_api(&repo);
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("first.txt"), "first\n").unwrap();
    api.finalize_commit(&worktree, "first").await.unwrap();
    let first_tip = api.tip(&worktree).await.unwrap();
    assert!(matches!(
        merge_head(&api, &repo, &first_tip, None).await.unwrap(),
        MergeResult::Merged(_)
    ));

    std::fs::write(worktree.join("second.txt"), "second\n").unwrap();
    api.finalize_commit(&worktree, "second").await.unwrap();
    let second_tip = api.tip(&worktree).await.unwrap();
    let merged = merge_head(&api, &repo, &second_tip, Some(&first_tip))
        .await
        .unwrap();

    assert!(matches!(merged, MergeResult::Merged(_)));
    assert!(repo.join("first.txt").exists());
    assert!(repo.join("second.txt").exists());
    assert!(matches!(
        merge_head(&api, &repo, &second_tip, Some(&second_tip))
            .await
            .unwrap(),
        MergeResult::AlreadyMerged
    ));
}

#[tokio::test]
async fn two_heads_merge_both_diffs() {
    let repo = repo("two-heads");
    let api = git_api(&repo);
    let (first, _) = add_head(&repo, &api, "h1-worker").await;
    let (second, _) = add_head(&repo, &api, "h2-tester").await;
    std::fs::write(first.join("first.txt"), "first\n").unwrap();
    std::fs::write(second.join("second.txt"), "second\n").unwrap();
    api.finalize_commit(&first, "first").await.unwrap();
    api.finalize_commit(&second, "second").await.unwrap();
    let first_tip = api.tip(&first).await.unwrap();
    let second_tip = api.tip(&second).await.unwrap();
    std::fs::write(repo.join("user-edit.txt"), "dirty\n").unwrap();

    assert!(matches!(
        merge_head(&api, &repo, &first_tip, None).await.unwrap(),
        MergeResult::Merged(_)
    ));
    assert!(matches!(
        merge_head(&api, &repo, &second_tip, None).await.unwrap(),
        MergeResult::Merged(_)
    ));

    assert!(repo.join("first.txt").exists());
    assert!(repo.join("second.txt").exists());
    assert!(repo.join("user-edit.txt").exists());
}

#[tokio::test]
async fn audit_reports_write_outside_worktree() {
    let repo = repo("audit-escape");
    let api = git_api(&repo);
    let (_, _) = add_head(&repo, &api, "h1-worker").await;
    let (sibling, _) = add_head(&repo, &api, "h2-worker").await;
    let watched = vec![repo.clone(), sibling.clone()];
    let snapshot = EscapeAudit::capture(&api, &repo, &watched).await.unwrap();

    std::fs::write(sibling.join("escape.txt"), "escaped\n").unwrap();
    let report = snapshot.compare(&api).await.unwrap();

    assert!(report.escaped_paths.contains(&sibling));
    assert!(!report.escaped_paths.contains(&repo));
    assert!(!report.git_metadata_changed);
}

#[tokio::test]
async fn hooks_dir_change_is_detected() {
    let repo = repo("audit-hooks");
    let api = git_api(&repo);
    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();
    std::fs::write(repo.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();

    let report = snapshot.compare(&api).await.unwrap();

    assert!(report.git_metadata_changed);
    assert!(report.escaped_paths.is_empty());
}

#[tokio::test]
async fn audit_detects_info_exclude_and_attributes_change() {
    let repo = repo("audit-info-files");
    let api = git_api(&repo);
    let info = repo.join(".git/info");
    std::fs::write(info.join("exclude"), "/.forge/\n").unwrap();
    std::fs::write(info.join("attributes"), "*.bin binary\n").unwrap();
    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();

    std::fs::write(info.join("exclude"), "/.forge/\n/tmp-copy/\n").unwrap();
    let report = snapshot.compare(&api).await.unwrap();
    assert!(report.git_metadata_changed);

    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();
    std::fs::write(info.join("attributes"), "*.bin binary\n*.dat binary\n").unwrap();
    let report = snapshot.compare(&api).await.unwrap();
    assert!(report.git_metadata_changed);
    assert!(report.escaped_paths.is_empty());
}

#[tokio::test]
async fn audit_detects_worktree_config_and_main_ref_change() {
    let repo = repo("audit-git-metadata");
    let api = git_api(&repo);
    let (_, _) = add_head(&repo, &api, "h1-worker").await;
    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();

    let worktree_meta = repo
        .join(".git/worktrees")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(
        worktree_meta.join("config.worktree"),
        "[core]\n\tbare = false\n",
    )
    .unwrap();
    let report = snapshot.compare(&api).await.unwrap();
    assert!(report.git_metadata_changed);

    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();
    std::fs::write(
        repo.join(".git/config.worktree"),
        "[core]
	bare = false
",
    )
    .unwrap();
    let report = snapshot.compare(&api).await.unwrap();
    assert!(report.git_metadata_changed);

    let snapshot = EscapeAudit::capture(&api, &repo, std::slice::from_ref(&repo))
        .await
        .unwrap();
    let tree = git(&repo, &["write-tree"]);
    let parent = git(&repo, &["rev-parse", "HEAD"]);
    let commit = git(
        &repo,
        &["commit-tree", &tree, "-p", &parent, "-m", "move main"],
    );
    git(&repo, &["update-ref", "refs/heads/main", &commit]);
    let report = snapshot.compare(&api).await.unwrap();
    assert!(report.git_metadata_changed);
}

#[tokio::test]
async fn close_keeps_branch_with_unmerged_commits() {
    let repo = repo("close-keeps-branch");
    let api = git_api(&repo);
    let (worktree, branch) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("new.txt"), "new\n").unwrap();
    api.finalize_commit(&worktree, "head work").await.unwrap();

    let removed = api
        .remove(&repo, &worktree, &branch, false, None)
        .await
        .unwrap();

    assert!(!removed.branch_deleted);
    assert!(!worktree.exists());
    assert!(ref_exists(&repo, &branch));

    let discarded = api
        .remove(
            &repo,
            &worktree,
            &branch,
            true,
            Some("refs/forge/heads-closed/test-h1-worker"),
        )
        .await
        .unwrap();
    assert!(discarded.branch_deleted);
    assert!(!ref_exists(&repo, &branch));
    assert!(ref_exists(&repo, "refs/forge/heads-closed/test-h1-worker"));
}

#[tokio::test]
async fn forge_git_calls_ignore_repo_hooks() {
    let repo = repo("hooks-ignored");
    let api = git_api(&repo);
    let hook = repo.join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&hook).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&hook, permissions).unwrap();
    }
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    let direct = Command::new("git")
        .arg("-C")
        .arg(&worktree)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(["commit", "--allow-empty", "-m", "hook probe"])
        .output()
        .unwrap();
    assert!(!direct.status.success(), "the test hook must be active");
    std::fs::write(worktree.join("new.txt"), "new\n").unwrap();

    let outcome = api.finalize_commit(&worktree, "head work").await.unwrap();

    assert!(matches!(outcome, FinalizeOutcome::Committed(_)));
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

#[tokio::test]
async fn merge_refuses_symlink_escape() {
    let repo = repo("symlink-escape");
    let api = git_api(&repo);
    let outside = repo.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::create_dir_all(worktree.join("link")).unwrap();
    std::fs::write(worktree.join("link/target.txt"), "evil\n").unwrap();
    api.finalize_commit(&worktree, "head work").await.unwrap();
    let tip = api.tip(&worktree).await.unwrap();
    link_dir(&outside, &repo.join("link"));

    let err = merge_head(&api, &repo, &tip, None).await.unwrap_err();

    assert!(matches!(err, GitError::UnsafePath(_)), "{err:?}");
    assert!(!outside.join("target.txt").exists());
}

#[tokio::test]
async fn binary_and_rename_survive_merge() {
    let repo = repo("binary-rename");
    let api = git_api(&repo);
    let (worktree, _) = add_head(&repo, &api, "h1-worker").await;
    std::fs::write(worktree.join("blob.bin"), [0, 159, 146, 150, 0, 1]).unwrap();
    git(&worktree, &["add", "blob.bin"]);
    git(&worktree, &["commit", "-m", "binary"]);
    git(&worktree, &["mv", "blob.bin", "renamed.bin"]);
    git(&worktree, &["commit", "-m", "rename"]);
    let tip = api.tip(&worktree).await.unwrap();

    let merged = merge_head(&api, &repo, &tip, None).await.unwrap();

    assert!(matches!(merged, MergeResult::Merged(_)));
    assert_eq!(
        std::fs::read(repo.join("renamed.bin")).unwrap(),
        [0, 159, 146, 150, 0, 1]
    );
    assert!(!repo.join("blob.bin").exists());
}
