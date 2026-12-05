#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::harness::{Harness, code, harness};
use forge_core::agent::AgentMode;
use forge_core::surface::SurfaceErrorCode;
use forge_core::{Event, Topic};
use forge_daemon::client::Client;

async fn editor_events(client: &mut Client, wait: Duration) -> Vec<Event> {
    let mut found = Vec::new();
    while let Ok(Ok((_, event))) = tokio::time::timeout(wait, client.next_event()).await {
        if event.kind == "editor.open" {
            found.push(event);
        }
    }
    found
}

async fn listener(h: &Harness) -> Client {
    let client = Client::connect(&h.daemon.data, "surface-editor-listener")
        .await
        .unwrap();
    client
        .subscribe(None, Some(Topic::project(h.project)))
        .await
        .unwrap();
    client
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editor_open_publishes_one_event_with_path_and_line() {
    let h = harness("editor-open").await;
    let root = h
        .client
        .list_projects()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == h.project)
        .unwrap()
        .root;
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src").join("main.rs"), "fn main() {}\n").unwrap();
    let before = std::fs::read(root.join("src").join("main.rs")).unwrap();
    let mut events = listener(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let out = h
        .act(
            Some(&cap),
            "editor.open",
            serde_json::json!({"path": "./src\\main.rs", "line": 7}),
        )
        .await
        .unwrap();
    assert_eq!(out["data"]["asked"], true);

    let found = editor_events(&mut events, Duration::from_millis(600)).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].topic, Topic::project(h.project));
    assert_eq!(found[0].payload["path"], "src/main.rs");
    assert_eq!(found[0].payload["line"], 7);
    assert_eq!(found[0].payload["project"], h.project.0);
    assert_eq!(
        std::fs::read(root.join("src").join("main.rs")).unwrap(),
        before
    );
    h.finish(&[held]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editor_open_refuses_paths_outside_the_project() {
    let h = harness("editor-outside").await;
    let root = h
        .client
        .list_projects()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == h.project)
        .unwrap()
        .root;
    let outside = root.with_file_name(format!(
        "{}-outside",
        root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "x").unwrap();
    std::fs::write(root.join("ok.txt"), "x").unwrap();
    let mut events = listener(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let file = outside.join("secret.txt");
    let absolute = file.to_string_lossy().into_owned();
    for path in ["../secret.txt", "sub/../../x", absolute.as_str()] {
        let refused = h
            .act(Some(&cap), "editor.open", serde_json::json!({"path": path}))
            .await;
        assert_eq!(code(refused), SurfaceErrorCode::NotAllowed, "{path}");
    }

    let missing = h
        .act(
            Some(&cap),
            "editor.open",
            serde_json::json!({"path": "nope.rs", "line": 1}),
        )
        .await;
    assert_eq!(code(missing), SurfaceErrorCode::BadInput);
    let folder = h
        .act(Some(&cap), "editor.open", serde_json::json!({"path": "."}))
        .await;
    assert_eq!(code(folder), SurfaceErrorCode::BadInput);

    let link = root.join("link-out");
    let linked = link_dir(&outside, &link);
    if linked {
        let through = h
            .act(
                Some(&cap),
                "editor.open",
                serde_json::json!({"path": "link-out/secret.txt"}),
            )
            .await;
        assert_eq!(code(through), SurfaceErrorCode::NotAllowed);
    }

    let found = editor_events(&mut events, Duration::from_millis(400)).await;
    assert!(found.is_empty(), "{found:?}");
    let allowed = h
        .act(
            Some(&cap),
            "editor.open",
            serde_json::json!({"path": "ok.txt"}),
        )
        .await;
    assert!(allowed.is_ok());
    h.finish(&[held]).await;
}

#[cfg(unix)]
fn link_dir(target: &std::path::Path, link: &std::path::Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn link_dir(target: &std::path::Path, link: &std::path::Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}
