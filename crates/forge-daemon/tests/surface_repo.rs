#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::harness::{Harness, code, harness};
use forge_core::Topic;
use forge_core::agent::AgentMode;
use forge_core::surface::SurfaceErrorCode;
use forge_daemon::client::Client;
use serde_json::{Value, json};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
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
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn original() -> String {
    (1..=30).map(|n| format!("line {n}\n")).collect()
}

fn edited(lines: &[usize], word: &str) -> String {
    (1..=30)
        .map(|n| {
            if lines.contains(&n) {
                format!("{word} {n}\n")
            } else {
                format!("line {n}\n")
            }
        })
        .collect()
}

async fn repo_harness(name: &str) -> (Harness, PathBuf) {
    let h = harness(name).await;
    let root = h
        .client
        .list_projects()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == h.project)
        .unwrap()
        .root;
    git(&root, &["init", "-b", "main"]);
    std::fs::write(root.join("a.txt"), original()).unwrap();
    std::fs::write(root.join("b.txt"), "b\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "initial"]);
    (h, root)
}

fn text(value: &Value) -> &str {
    value["text"].as_str().unwrap()
}

fn hunk_ids(diff: &Value) -> Vec<String> {
    text(diff)
        .lines()
        .filter_map(|line| line.strip_prefix("hunk "))
        .filter_map(|rest| rest.split(' ').next())
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn agent_stages_two_named_hunks_and_commits() {
    let (h, root) = repo_harness("repo-two-hunks").await;
    std::fs::write(root.join("a.txt"), edited(&[2, 28], "changed")).unwrap();
    std::fs::write(root.join("untracked.txt"), "keep me out\n").unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let status = h.read(Some(&cap), "repo.status", json!({})).await.unwrap();
    let lines: Vec<&str> = text(&status).lines().collect();
    assert!(
        lines[0].starts_with(&format!(
            "repo.status · project {} · main · head ",
            h.project.0
        )),
        "{}",
        lines[0]
    );
    assert!(lines.contains(&".M a.txt"), "{lines:?}");
    assert!(lines.contains(&"?? untracked.txt"), "{lines:?}");

    let diff = h
        .read(Some(&cap), "repo.diff", json!({"path": "a.txt"}))
        .await
        .unwrap();
    assert!(
        text(&diff).starts_with("repo.diff · a.txt · unstaged · 2 hunks · rev "),
        "{}",
        text(&diff)
    );
    let ids = hunk_ids(&diff);
    assert_eq!(ids.len(), 2, "{}", text(&diff));
    assert!(text(&diff).contains("stage one: forge_do(\"repo.stage\""));

    for id in &ids {
        let out = h
            .act(
                Some(&cap),
                "repo.stage",
                json!({"path": "a.txt", "hunk": id}),
            )
            .await
            .unwrap();
        assert_eq!(text(&out), format!("staged hunk {} of a.txt", &id[..8]));
    }
    let status = h.read(Some(&cap), "repo.status", json!({})).await.unwrap();
    assert!(text(&status).contains("\nM. a.txt"), "{}", text(&status));
    let unstaged = h
        .read(Some(&cap), "repo.diff", json!({"path": "a.txt"}))
        .await
        .unwrap();
    assert!(hunk_ids(&unstaged).is_empty());

    let out = h
        .act(Some(&cap), "repo.commit", json!({"message": "two hunks"}))
        .await
        .unwrap();
    assert!(text(&out).starts_with("committed "), "{}", text(&out));
    assert_eq!(
        text(&out).len(),
        "committed ".len() + 7 + " \"two hunks\"".len()
    );
    assert!(text(&out).ends_with(" \"two hunks\""), "{}", text(&out));

    assert_eq!(
        git(&root, &["status", "--porcelain"]).trim(),
        "?? untracked.txt"
    );
    assert_eq!(git(&root, &["log", "--format=%s"]).lines().count(), 2);
    assert_eq!(
        git(&root, &["show", "HEAD:a.txt"]),
        edited(&[2, 28], "changed")
    );
    h.finish(&[held]).await;
}

#[tokio::test]
async fn stage_with_a_changed_diff_is_stale() {
    let (h, root) = repo_harness("repo-stale").await;
    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let diff = h
        .read(Some(&cap), "repo.diff", json!({"path": "a.txt"}))
        .await
        .unwrap();
    let ids = hunk_ids(&diff);
    assert_eq!(ids.len(), 1);

    std::fs::write(root.join("a.txt"), edited(&[2], "rewritten")).unwrap();
    let err = h
        .act(
            Some(&cap),
            "repo.stage",
            json!({"path": "a.txt", "hunk": ids[0]}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::Stale);
    assert!(err.message.contains("read repo.diff again"), "{err}");
    assert_eq!(
        err.next.as_deref(),
        Some(r#"forge_read("repo.diff", {"path": "a.txt"})"#)
    );
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]).trim(), "");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn stage_answers_with_an_unstage_undo() {
    let (h, root) = repo_harness("repo-undo").await;
    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let diff = h
        .read(Some(&cap), "repo.diff", json!({"path": "a.txt"}))
        .await
        .unwrap();
    let ids = hunk_ids(&diff);

    let staged = h
        .client
        .act(
            Some(cap.clone()),
            "repo.stage",
            json!({"path": "a.txt", "hunk": ids[0]}),
        )
        .await
        .unwrap()
        .unwrap();
    let undo = staged
        .undo
        .expect("a stage that changed something has an undo");
    assert!(
        undo.starts_with(r#"forge_do("repo.unstage", {"path": "a.txt"})"#),
        "{undo}"
    );
    assert!(
        undo.ends_with(r#"forge_read("repo.diff", {"path": "a.txt", "staged": true})"#),
        "{undo}"
    );
    assert_eq!(
        git(&root, &["diff", "--cached", "--name-only"]).trim(),
        "a.txt"
    );

    let staged_diff = h
        .read(
            Some(&cap),
            "repo.diff",
            json!({"path": "a.txt", "staged": true}),
        )
        .await
        .unwrap();
    assert!(
        text(&staged_diff).contains("· staged · 1 hunk ·"),
        "{}",
        text(&staged_diff)
    );
    let staged_ids = hunk_ids(&staged_diff);
    assert_eq!(staged_ids.len(), 1);
    assert!(text(&staged_diff).contains("unstage one: forge_do(\"repo.unstage\""));

    let out = h
        .act(
            Some(&cap),
            "repo.unstage",
            json!({"path": "a.txt", "hunk": staged_ids[0]}),
        )
        .await
        .unwrap();
    assert_eq!(
        text(&out),
        format!("unstaged hunk {} of a.txt", &staged_ids[0][..8])
    );
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]).trim(), "");
    assert_eq!(git(&root, &["status", "--porcelain"]).trim(), "M a.txt");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn discard_needs_approval_and_names_the_window_path() {
    let (h, root) = repo_harness("repo-discard").await;
    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let err = h
        .act(Some(&cap), "repo.discard", json!({"path": "a.txt"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::NeedsApproval);
    assert!(err.message.contains("ask the user"), "{err}");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        edited(&[2], "changed")
    );

    let spec = forge_core::surface::catalogue::catalogue()
        .action("repo.discard")
        .unwrap();
    assert!(spec.person.is_some_and(|p| p.contains("Source control")));

    let mut listener = Client::connect(&h.daemon.data, "repo-listener")
        .await
        .unwrap();
    listener
        .subscribe(None, Some(Topic::session(h.session)))
        .await
        .unwrap();
    h.client.interrupt_turn(held).await.unwrap();
    while listener.next_event().await.unwrap().1.kind != "turn.ended" {}
    let out = h
        .act(
            None,
            "repo.discard",
            json!({"path": "a.txt", "project": h.project.0}),
        )
        .await
        .unwrap();
    assert!(text(&out).starts_with("discarded a.txt"), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        original()
    );
    h.finish(&[]).await;
}

#[tokio::test]
async fn branch_create_and_switch_refused_when_dirty() {
    let (h, root) = repo_harness("repo-branches").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let created = h
        .act(
            Some(&cap),
            "repo.branch.create",
            json!({"name": "feature/x"}),
        )
        .await
        .unwrap();
    assert!(text(&created).starts_with("created branch feature/x at HEAD"));
    let branches = h
        .read(Some(&cap), "repo.branches", json!({}))
        .await
        .unwrap();
    assert!(
        text(&branches).contains("current main · 2 branches"),
        "{}",
        text(&branches)
    );
    assert!(text(&branches).contains("\n* main"));
    assert!(text(&branches).contains("\n  feature/x"));

    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let err = h
        .act(
            Some(&cap),
            "repo.branch.switch",
            json!({"name": "feature/x"}),
        )
        .await
        .unwrap_err();
    assert!(err.message.contains("uncommitted changes"), "{err}");
    assert!(
        err.next
            .as_deref()
            .is_some_and(|n| n.contains("repo.status"))
    );
    assert_eq!(git(&root, &["branch", "--show-current"]).trim(), "main");

    git(&root, &["checkout", "--", "a.txt"]);
    let out = h
        .act(
            Some(&cap),
            "repo.branch.switch",
            json!({"name": "feature/x"}),
        )
        .await
        .unwrap();
    assert_eq!(text(&out), "switched to branch feature/x");
    assert_eq!(
        git(&root, &["branch", "--show-current"]).trim(),
        "feature/x"
    );
    let branches = h
        .read(Some(&cap), "repo.branches", json!({}))
        .await
        .unwrap();
    assert!(
        text(&branches).contains("\n* feature/x"),
        "{}",
        text(&branches)
    );

    let err = h
        .act(Some(&cap), "repo.branch.create", json!({"name": "-D"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn repo_errors_teach_through_the_door() {
    let (h, root) = repo_harness("repo-errors").await;
    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let (cap_a, held_a) = h.agent(h.session, AgentMode::Build).await;

    for path in [
        "../outside.txt",
        "/etc/passwd",
        "C:/Windows/win.ini",
        ".git/config",
    ] {
        let err = h
            .act(Some(&cap_a), "repo.stage", json!({"path": path}))
            .await
            .unwrap_err();
        assert_eq!(err.code, SurfaceErrorCode::BadInput, "{path}");
        assert!(err.example.is_some());
        let err = h
            .read(Some(&cap_a), "repo.diff", json!({"path": path}))
            .await
            .unwrap_err();
        assert_eq!(err.code, SurfaceErrorCode::BadInput, "{path}");
    }
    let err = h
        .act(
            Some(&cap_a),
            "repo.stage",
            json!({"path": "a.txt", "hunk": "nope"}),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    let err = h
        .act(Some(&cap_a), "repo.stage", json!({"pth": "a.txt"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    assert!(err.next.as_deref().is_some_and(|n| n.contains("path")));

    let other = h.client.create_session(h.project).await.unwrap().session.id;
    let (_cap_b, held_b) = h.agent(other, AgentMode::Build).await;
    let err = h
        .act(Some(&cap_a), "repo.stage", json!({"path": "a.txt"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::Busy);
    assert!(err.message.contains("another session"), "{err}");
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]).trim(), "");
    let read = h
        .read(Some(&cap_a), "repo.status", json!({}))
        .await
        .unwrap();
    assert!(text(&read).contains(".M a.txt"));
    h.finish(&[held_a, held_b]).await;
}

#[tokio::test]
async fn plan_mode_agents_read_but_cannot_write() {
    let (h, root) = repo_harness("repo-plan").await;
    std::fs::write(root.join("a.txt"), edited(&[2], "changed")).unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Plan).await;
    let read = h.read(Some(&cap), "repo.status", json!({})).await.unwrap();
    assert!(text(&read).contains(".M a.txt"));
    assert_eq!(
        code(
            h.act(Some(&cap), "repo.stage", json!({"path": "a.txt"}))
                .await
        ),
        SurfaceErrorCode::NotAllowed
    );
    assert_eq!(
        code(
            h.act(Some(&cap), "repo.commit", json!({"message": "x"}))
                .await
        ),
        SurfaceErrorCode::NotAllowed
    );
    h.finish(&[held]).await;
}

#[tokio::test]
async fn a_folder_without_git_answers_unavailable() {
    let h = harness("repo-no-git").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let err = h
        .read(Some(&cap), "repo.status", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.code, SurfaceErrorCode::Unavailable);
    assert!(err.message.contains("not a git repository"), "{err}");
    assert!(err.next.as_deref().is_some_and(|n| n.contains("git init")));
    h.finish(&[held]).await;
}
