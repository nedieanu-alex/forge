#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use forge_core::hydra::{HeadCall, HeadReply, HeadsView, McpScope, UiAccess};
use forge_core::index::{IndexCall, IndexError, IndexReply};
use forge_core::ui_drive::{ActReport, Hit, UiError, UiReply, UiRequest};
use forge_mcp::{BoxFuture, ServerConfig, ToolBackend, ToolError, serve};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, split};

#[derive(Clone)]
struct Fake {
    scope: McpScope,
    seen: Arc<Mutex<Vec<UiRequest>>>,
    answer: Result<UiReply, UiError>,
}

impl Fake {
    fn new(access: UiAccess, answer: Result<UiReply, UiError>) -> Self {
        Fake {
            scope: McpScope::index_only().with_ui(access),
            seen: Arc::default(),
            answer,
        }
    }
}

impl ToolBackend for Fake {
    fn scope(&self) -> McpScope {
        self.scope
    }

    fn heads<'a>(&'a self, _call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>> {
        Box::pin(async {
            Ok(HeadReply::Listed(HeadsView {
                pair: None,
                heads: vec![],
            }))
        })
    }

    fn index<'a>(
        &'a self,
        _call: IndexCall,
    ) -> BoxFuture<'a, Result<Result<IndexReply, IndexError>, ToolError>> {
        Box::pin(async { Ok(Err(IndexError::NotInstalled)) })
    }

    fn ui<'a>(
        &'a self,
        request: UiRequest,
    ) -> BoxFuture<'a, Result<Result<UiReply, UiError>, ToolError>> {
        Box::pin(async move {
            self.seen.lock().expect("lock").push(request);
            Ok(self.answer.clone())
        })
    }
}

async fn rpc(backend: Fake, request: Value) -> Value {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(serve(server, backend, ServerConfig::default()));
    let (read, mut writer) = split(client);
    let mut reader = BufReader::new(read);
    let mut bytes = serde_json::to_vec(&request).expect("encode");
    bytes.push(b'\n');
    writer.write_all(&bytes).await.expect("write");
    let mut line = String::new();
    reader.read_line(&mut line).await.expect("read");
    writer.shutdown().await.expect("close");
    task.await.expect("join").expect("serve");
    serde_json::from_str(&line).expect("json")
}

async fn call_tool(backend: Fake, name: &str, arguments: Value) -> (bool, String) {
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    });
    let answer = rpc(backend, request).await;
    let result = &answer["result"];
    (
        result["isError"].as_bool().expect("isError"),
        result["content"][0]["text"]
            .as_str()
            .expect("text")
            .to_owned(),
    )
}

async fn listed_ui_names(access: UiAccess) -> Vec<String> {
    let answer = rpc(
        Fake::new(access, Err(UiError::NoWindow)),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .await;
    answer["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .filter(|name| name.starts_with("forge_ui_"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn ui_tools_listed_by_access() {
    assert!(listed_ui_names(UiAccess::None).await.is_empty());
    assert_eq!(
        listed_ui_names(UiAccess::Read).await,
        [
            "forge_ui_snapshot",
            "forge_ui_wait_for",
            "forge_ui_assert",
            "forge_ui_screenshot"
        ]
    );
    let drive = listed_ui_names(UiAccess::Drive).await;
    assert_eq!(drive.len(), 8);
    for name in [
        "forge_ui_click",
        "forge_ui_type",
        "forge_ui_key",
        "forge_ui_scroll",
    ] {
        assert!(drive.iter().any(|listed| listed == name), "{name}");
    }
}

#[tokio::test]
async fn ui_click_text_reports_hit_focus_changes_ran() {
    let report = ActReport {
        hit: Hit::Other {
            wanted: "title.browser.mine".into(),
            got: "[n41] \"title bar drag area\"".into(),
        },
        focus: None,
        changes: vec![
            "+ button \"Back\" [browser.back]".into(),
            "~ switch \"Code\" selected".into(),
        ],
        more_changes: 3,
        notices: vec!["notice.saved: Saved".into()],
        declared: Some("browser.open".into()),
        ran: vec!["browser.open".into()],
        settled: true,
        settled_ms: 180,
    };
    let backend = Fake::new(UiAccess::Drive, Ok(UiReply::Acted(report)));
    let seen = backend.seen.clone();
    let (error, text) = call_tool(
        backend,
        "forge_ui_click",
        json!({"target": "title.browser.mine"}),
    )
    .await;
    assert!(!error);
    insta::assert_snapshot!(text);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn ui_errors_are_tool_errors_with_teaching_text() {
    let backend = Fake::new(
        UiAccess::Drive,
        Err(UiError::StaleRef {
            reference: "n9".into(),
        }),
    );
    let (error, text) = call_tool(backend, "forge_ui_click", json!({"target": "n9"})).await;
    assert!(error);
    assert!(text.contains("forge_ui_snapshot"), "{text}");
}

#[tokio::test]
async fn invalid_input_is_refused_before_the_backend() {
    let backend = Fake::new(UiAccess::Drive, Err(UiError::NoWindow));
    let seen = backend.seen.clone();
    let (error, text) = call_tool(
        backend.clone(),
        "forge_ui_wait_for",
        json!({"kind": "exists", "target": "n1", "timeout_s": 200}),
    )
    .await;
    assert!(error && text.starts_with("bad_input"), "{text}");
    let (error, text) = call_tool(
        backend.clone(),
        "forge_ui_click",
        json!({"target": "Not An Id"}),
    )
    .await;
    assert!(error && text.starts_with("bad_input"), "{text}");
    let (error, _) = call_tool(backend, "forge_ui_key", json!({"key": " "})).await;
    assert!(error);
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn read_access_cannot_call_drive_tools() {
    let backend = Fake::new(UiAccess::Read, Err(UiError::NoWindow));
    let seen = backend.seen.clone();
    let (error, text) = call_tool(backend, "forge_ui_click", json!({"target": "n1"})).await;
    assert!(error && text.contains("unknown tool"), "{text}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn type_key_and_scroll_forward_typed_requests() {
    let backend = Fake::new(
        UiAccess::Drive,
        Ok(UiReply::Waited {
            met: true,
            observed: "ok".into(),
        }),
    );
    let seen = backend.seen.clone();
    call_tool(
        backend.clone(),
        "forge_ui_type",
        json!({"text": "hi", "target": "composer.input", "submit": true}),
    )
    .await;
    call_tool(
        backend.clone(),
        "forge_ui_key",
        json!({"key": "K", "mods": ["ctrl", "shift"]}),
    )
    .await;
    call_tool(
        backend,
        "forge_ui_scroll",
        json!({"lines": -3, "target": "transcript"}),
    )
    .await;
    let seen = seen.lock().unwrap();
    assert!(matches!(&seen[0], UiRequest::Type { submit: true, text, .. } if text == "hi"));
    assert!(
        matches!(&seen[1], UiRequest::Key { mods, .. } if mods.ctrl && mods.shift && !mods.alt)
    );
    assert!(matches!(&seen[2], UiRequest::Scroll { lines: -3, .. }));
}

#[tokio::test]
async fn default_backend_says_unavailable() {
    struct Plain;
    impl ToolBackend for Plain {
        fn scope(&self) -> McpScope {
            McpScope::index_only().with_ui(UiAccess::Read)
        }
        fn heads<'a>(&'a self, _call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>> {
            Box::pin(async { Err(ToolError::new("no")) })
        }
        fn index<'a>(
            &'a self,
            _call: IndexCall,
        ) -> BoxFuture<'a, Result<Result<IndexReply, IndexError>, ToolError>> {
            Box::pin(async { Err(ToolError::new("no")) })
        }
    }
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "forge_ui_snapshot", "arguments": {}}
    });
    let (client, server) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(serve(server, Plain, ServerConfig::default()));
    let (read, mut writer) = split(client);
    let mut bytes = serde_json::to_vec(&request).expect("encode");
    bytes.push(b'\n');
    writer.write_all(&bytes).await.expect("write");
    let mut line = String::new();
    BufReader::new(read)
        .read_line(&mut line)
        .await
        .expect("read");
    writer.shutdown().await.expect("close");
    task.await.expect("join").expect("serve");
    let answer: Value = serde_json::from_str(&line).expect("json");
    assert_eq!(answer["result"]["isError"], true);
    assert!(
        answer["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .starts_with("unavailable")
    );
}
