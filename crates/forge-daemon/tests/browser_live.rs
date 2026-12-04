#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Live check of the browser `+` path through a real daemon and a real, headless Chrome.
//! Run by hand: set `FORGE_CFT_INSTALL_ROOT` to an installed Chrome for Testing folder (the
//! `chrome-for-testing-<version>` directory) and pass `--run-ignored only`.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{config, data_dir, scratch_base, start};
use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply};
use forge_daemon::client::Client;
use forge_store::{SqliteStore, Store};

#[tokio::test]
#[ignore = "launches real headless Chrome"]
async fn live_user_tab_opens_and_shows_in_the_view() {
    let install = std::path::PathBuf::from(
        std::env::var_os("FORGE_CFT_INSTALL_ROOT").expect("set FORGE_CFT_INSTALL_ROOT"),
    );
    let data = data_dir("live-user-tab");
    let record = serde_json::json!({
        "version": 1,
        "entries": [{
            "name": "chrome-for-testing",
            "version": forge_browser::pins::CFT_VERSION,
            "path": install,
            "size_bytes": 1,
            "installed_by": {"kind": "user"},
            "installed_at_ms": 1,
            "project_root": null,
            "user_chosen_location": true
        }]
    });
    std::fs::write(
        data.root().join("installs.json"),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();
    let project_root = scratch_base().join(format!("live-user-tab-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&project_root);
    std::fs::create_dir_all(&project_root).unwrap();
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("store"));
    let project = store
        .upsert_project(&project_root, "live-user-tab")
        .expect("project");
    let _daemon = start(config(&data), store.clone()).await;
    let client = Client::connect(&data, "live-user-tab")
        .await
        .expect("client");

    let view = client
        .browser(
            None,
            BrowserRequest::View {
                project: project.id,
            },
        )
        .await
        .expect("view reply");
    println!("view before: {:?}", view.result);

    let started = Instant::now();
    let opened = tokio::time::timeout(
        Duration::from_secs(60),
        client.browser(
            None,
            BrowserRequest::OpenUserTab {
                project: project.id,
                url: None,
            },
        ),
    )
    .await
    .expect("open did not hang")
    .expect("open reply");
    println!("open after {:?}: {:?}", started.elapsed(), opened.result);
    let tab = match opened.result {
        Ok(BrowserServiceReply::Tab { tab }) => tab,
        other => panic!("unexpected open reply: {other:?}"),
    };
    let view = client
        .browser(
            None,
            BrowserRequest::View {
                project: project.id,
            },
        )
        .await
        .expect("view reply");
    println!("view after: {:?}", view.result);
    match view.result {
        Ok(BrowserServiceReply::View { view }) => {
            assert!(
                view.tabs.iter().any(|row| row.id == tab),
                "new tab is listed"
            );
        }
        other => panic!("unexpected view reply: {other:?}"),
    }
}
