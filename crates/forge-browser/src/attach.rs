use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::cdp::{CdpError, CdpLink, CdpSession, WsCdpLink};

pub const WEBVIEW2_USER_DATA: &str = "EBWebView";

pub fn webview_user_data_dir(profile: &Path) -> PathBuf {
    profile.join(WEBVIEW2_USER_DATA)
}

pub fn parse_devtools_active_port(text: &str) -> Option<(u16, String)> {
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse::<u16>().ok()?;
    let path = lines.next()?.trim();
    (port != 0 && path.starts_with('/')).then(|| (port, path.to_owned()))
}

pub fn read_devtools_active_port(user_data_dir: &Path) -> Option<(u16, String)> {
    let text = std::fs::read_to_string(user_data_dir.join("DevToolsActivePort")).ok()?;
    parse_devtools_active_port(&text)
}

pub fn devtools_ws_url(port: u16, path: &str) -> String {
    format!("ws://127.0.0.1:{port}{path}")
}

pub async fn attach_user_data_dir(
    user_data_dir: &Path,
    timeout: Duration,
) -> Result<WsCdpLink, CdpError> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some((port, path)) = read_devtools_active_port(user_data_dir) {
            return WsCdpLink::connect(devtools_ws_url(port, &path)).await;
        }
        if Instant::now() >= deadline {
            return Err(CdpError::Transport(format!(
                "no DevToolsActivePort in {} after {} s",
                user_data_dir.display(),
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn attach_first_page(link: &dyn CdpLink) -> Result<CdpSession, CdpError> {
    let targets = link.send(None, "Target.getTargets", json!({})).await?;
    let target = targets
        .get("targetInfos")
        .and_then(Value::as_array)
        .and_then(|infos| {
            infos
                .iter()
                .find(|info| info.get("type").and_then(Value::as_str) == Some("page"))
        })
        .and_then(|info| info.get("targetId").and_then(Value::as_str))
        .ok_or_else(|| CdpError::Chrome("no page target".into()))?
        .to_owned();
    let attached = link
        .send(
            None,
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
        )
        .await?;
    attached
        .get("sessionId")
        .and_then(Value::as_str)
        .map(|id| CdpSession(id.to_owned()))
        .ok_or_else(|| CdpError::Chrome("attachToTarget returned no sessionId".into()))
}

pub async fn evaluate(
    link: &dyn CdpLink,
    session: &CdpSession,
    expression: &str,
) -> Result<Value, CdpError> {
    let reply = link
        .send(
            Some(session.clone()),
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
        )
        .await?;
    if let Some(details) = reply.get("exceptionDetails") {
        return Err(CdpError::Chrome(format!("evaluate threw: {details}")));
    }
    Ok(reply
        .get("result")
        .and_then(|result| result.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

pub async fn navigate_and_evaluate(
    link: &dyn CdpLink,
    url: &str,
    expression: &str,
) -> Result<(CdpSession, Value), CdpError> {
    let session = attach_first_page(link).await?;
    link.send(
        Some(session.clone()),
        "Page.navigate",
        json!({ "url": url }),
    )
    .await?;
    let value = evaluate(link, &session, expression).await?;
    Ok((session, value))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;
    use crate::fake_cdp::FakeCdp;

    #[test]
    fn devtools_active_port_parses_port_and_browser_path() {
        assert_eq!(
            parse_devtools_active_port("51234\n/devtools/browser/abc-def\n"),
            Some((51234, "/devtools/browser/abc-def".to_owned()))
        );
        assert_eq!(
            parse_devtools_active_port("51234\r\n/devtools/browser/x\r\n"),
            Some((51234, "/devtools/browser/x".to_owned()))
        );
        assert_eq!(parse_devtools_active_port(""), None);
        assert_eq!(parse_devtools_active_port("51234\n"), None);
        assert_eq!(parse_devtools_active_port("0\n/devtools/browser/x"), None);
        assert_eq!(
            parse_devtools_active_port("http\n/devtools/browser/x"),
            None
        );
        assert_eq!(parse_devtools_active_port("80\ndevtools"), None);
    }

    #[test]
    fn webview_port_file_lives_under_the_project_profile() {
        let profile = crate::views::profile_dir(Path::new("project"));
        assert_eq!(
            webview_user_data_dir(&profile),
            Path::new("project/.forge/browser/profile/EBWebView")
        );
    }

    #[test]
    fn port_file_is_read_from_the_user_data_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_devtools_active_port(dir.path()), None);
        std::fs::write(
            dir.path().join("DevToolsActivePort"),
            "9333\n/devtools/browser/id",
        )
        .expect("write");
        assert_eq!(
            read_devtools_active_port(dir.path()),
            Some((9333, "/devtools/browser/id".to_owned()))
        );
        assert_eq!(
            devtools_ws_url(9333, "/devtools/browser/id"),
            "ws://127.0.0.1:9333/devtools/browser/id"
        );
    }

    #[tokio::test]
    async fn attach_navigate_and_evaluate_uses_the_first_page_session() {
        let fake = FakeCdp::new();
        fake.respond_for(
            "Target.getTargets",
            json!({ "targetInfos": [
                { "targetId": "sw", "type": "service_worker" },
                { "targetId": "page-1", "type": "page" }
            ]}),
        );
        fake.respond_for("Target.attachToTarget", json!({ "sessionId": "s-1" }));
        fake.respond_for("Page.navigate", json!({ "frameId": "f" }));
        fake.respond_for(
            "Runtime.evaluate",
            json!({ "result": { "type": "number", "value": 2 } }),
        );
        let (session, value) = navigate_and_evaluate(&fake, "about:blank", "1+1")
            .await
            .expect("round trip");
        assert_eq!(session, CdpSession("s-1".into()));
        assert_eq!(value, json!(2));
        let calls = fake.calls();
        let methods: Vec<&str> = calls.iter().map(|call| call.method).collect();
        assert_eq!(
            methods,
            [
                "Target.getTargets",
                "Target.attachToTarget",
                "Page.navigate",
                "Runtime.evaluate"
            ]
        );
        assert_eq!(calls[1].params["targetId"], "page-1");
        assert_eq!(calls[2].session, Some(CdpSession("s-1".into())));
    }

    #[tokio::test]
    async fn attach_times_out_without_a_port_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let result = attach_user_data_dir(dir.path(), Duration::from_millis(150)).await;
        assert!(matches!(result, Err(CdpError::Transport(_))));
    }
}
