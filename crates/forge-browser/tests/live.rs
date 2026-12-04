#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::Duration;

use forge_browser::CdpLink;
use serde_json::json;

fn required_path(name: &str) -> PathBuf {
    let value = std::env::var_os(name)
        .unwrap_or_else(|| panic!("set {name} before running this ignored live test"));
    PathBuf::from(value)
}

#[tokio::test]
#[ignore = "attaches to the WebView2 of a running Forge window"]
async fn live_webview2_profile_attaches_and_evaluates() {
    use forge_browser::attach;

    let profile = required_path("FORGE_WEBVIEW_PROFILE");
    let user_data = attach::webview_user_data_dir(&profile);
    let (port, path) = attach::read_devtools_active_port(&user_data)
        .unwrap_or_else(|| panic!("no DevToolsActivePort in {}", user_data.display()));
    println!("DevToolsActivePort: {port} {path}");
    let link = attach::attach_user_data_dir(&user_data, Duration::from_secs(5))
        .await
        .expect("attach WsCdpLink");
    let version = link
        .send(None, "Browser.getVersion", json!({}))
        .await
        .expect("Browser.getVersion");
    println!("browser: {}", version["product"]);
    let (_, value) = attach::navigate_and_evaluate(&link, "about:blank", "1+1")
        .await
        .expect("navigate and evaluate");
    assert_eq!(value, json!(2));
}
