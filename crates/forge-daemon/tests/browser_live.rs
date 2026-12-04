#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply};
use forge_daemon::client::Client;

#[tokio::test]
#[ignore = "opens a tab in the WebView2 of a running Forge window"]
async fn live_webview_tab_opens_in_the_forge_window_and_answers_cdp() {
    let data = forge_paths::DataDir::from_flag(std::path::Path::new(
        &std::env::var_os("FORGE_LIVE_DATA_DIR").expect("set FORGE_LIVE_DATA_DIR"),
    ))
    .expect("data dir");
    let project = forge_core::ProjectId(
        std::env::var("FORGE_LIVE_PROJECT_ID")
            .expect("set FORGE_LIVE_PROJECT_ID")
            .parse()
            .expect("project id"),
    );
    let client = Client::connect(&data, "live-webview-tab")
        .await
        .expect("connect to the running daemon");
    let started = Instant::now();
    let opened = client
        .browser(None, BrowserRequest::OpenUserTab { project, url: None })
        .await
        .expect("open reply");
    println!("open after {:?}: {:?}", started.elapsed(), opened.result);
    let tab = match opened.result {
        Ok(BrowserServiceReply::Tab { tab }) => tab,
        other => panic!("unexpected open reply: {other:?}"),
    };
    let still = client
        .browser(None, BrowserRequest::Still { tab })
        .await
        .expect("still reply");
    match still.result {
        Ok(BrowserServiceReply::Still { jpeg }) => {
            assert!(jpeg.as_slice().starts_with(&[0xFF, 0xD8]), "a JPEG");
            println!("still: {} bytes", jpeg.as_slice().len());
        }
        other => panic!("unexpected still reply: {other:?}"),
    }
    let closed = client
        .browser(
            None,
            BrowserRequest::Admin(forge_core::ipc_browser::BrowserAdmin::CloseTab { tab }),
        )
        .await
        .expect("close reply");
    assert!(closed.result.is_ok(), "{closed:?}");
}
