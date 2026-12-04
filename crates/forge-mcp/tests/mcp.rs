#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use forge_core::browser::{BrowserAccess, BrowserCall, BrowserError, BrowserReply};
use forge_core::hydra::{
    CreateHead, HeadCall, HeadId, HeadReply, HeadsView, McpScope, WaitHeads, WaitMode, WaitResult,
    builtin_recipes,
};
use forge_core::index::{IndexCall, IndexError, IndexReply};
use forge_mcp::{
    BoxFuture, LATEST_PROTOCOL_VERSION, ServerConfig, ToolBackend, ToolError, clamp_wait_budget,
    head_call_from_tool, reply_text, serve,
};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf, split};
use tokio::task::JoinHandle;

#[derive(Clone)]
struct FakeBackend {
    scope: McpScope,
    reply: Arc<Mutex<Result<HeadReply, String>>>,
    calls: Arc<Mutex<Vec<HeadCall>>>,
    index_reply: Arc<Mutex<Result<Result<IndexReply, IndexError>, String>>>,
    index_calls: Arc<Mutex<Vec<IndexCall>>>,
    browser_reply: Arc<Mutex<Result<Result<BrowserReply, BrowserError>, String>>>,
    browser_calls: Arc<Mutex<Vec<BrowserCall>>>,
}

impl FakeBackend {
    fn listing() -> Self {
        let pair = builtin_recipes()[0].view();
        Self::with_reply(HeadReply::Listed(HeadsView {
            pair: Some(pair),
            heads: vec![],
        }))
    }

    fn with_reply(reply: HeadReply) -> Self {
        FakeBackend {
            scope: McpScope::heads_and_index(),
            reply: Arc::new(Mutex::new(Ok(reply))),
            calls: Arc::new(Mutex::new(Vec::new())),
            index_reply: Arc::new(Mutex::new(Ok(Err(IndexError::NotInstalled)))),
            index_calls: Arc::new(Mutex::new(Vec::new())),
            browser_reply: Arc::new(Mutex::new(Ok(Err(BrowserError::NoWindow)))),
            browser_calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn with_scope(mut self, scope: McpScope) -> Self {
        self.scope = scope;
        self
    }

    fn set_index_reply(&self, reply: Result<IndexReply, IndexError>) {
        *self.index_reply.lock().expect("index reply lock") = Ok(reply);
    }

    fn index_calls(&self) -> Vec<IndexCall> {
        self.index_calls.lock().expect("index calls lock").clone()
    }

    fn set_browser_reply(&self, reply: Result<BrowserReply, BrowserError>) {
        *self.browser_reply.lock().expect("browser reply lock") = Ok(reply);
    }

    fn browser_calls(&self) -> Vec<BrowserCall> {
        self.browser_calls
            .lock()
            .expect("browser calls lock")
            .clone()
    }

    fn set_error(&self, message: &str) {
        *self.reply.lock().expect("reply lock") = Err(message.to_owned());
    }

    fn calls(&self) -> Vec<HeadCall> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl ToolBackend for FakeBackend {
    fn scope(&self) -> McpScope {
        self.scope
    }

    fn heads<'a>(&'a self, call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>> {
        Box::pin(async move {
            self.calls.lock().expect("calls lock").push(call);
            self.reply
                .lock()
                .expect("reply lock")
                .clone()
                .map_err(ToolError::new)
        })
    }

    fn index<'a>(
        &'a self,
        call: IndexCall,
    ) -> BoxFuture<'a, Result<Result<IndexReply, IndexError>, ToolError>> {
        Box::pin(async move {
            self.index_calls
                .lock()
                .expect("index calls lock")
                .push(call);
            self.index_reply
                .lock()
                .expect("index reply lock")
                .clone()
                .map_err(ToolError::new)
        })
    }

    fn browser<'a>(
        &'a self,
        call: BrowserCall,
    ) -> BoxFuture<'a, Result<Result<BrowserReply, BrowserError>, ToolError>> {
        Box::pin(async move {
            self.browser_calls
                .lock()
                .expect("browser calls lock")
                .push(call);
            self.browser_reply
                .lock()
                .expect("browser reply lock")
                .clone()
                .map_err(ToolError::new)
        })
    }
}

struct Harness {
    writer: WriteHalf<DuplexStream>,
    reader: BufReader<ReadHalf<DuplexStream>>,
    task: JoinHandle<Result<(), forge_mcp::ServeError>>,
}

impl Harness {
    fn start(backend: FakeBackend) -> Self {
        Self::start_with_config(backend, ServerConfig::default())
    }

    fn start_with_config(backend: FakeBackend, config: ServerConfig) -> Self {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let task = tokio::spawn(serve(server, backend, config));
        let (read, writer) = split(client);
        Harness {
            writer,
            reader: BufReader::new(read),
            task,
        }
    }

    async fn send(&mut self, value: Value) {
        let mut bytes = serde_json::to_vec(&value).expect("encode request");
        bytes.push(b'\n');
        self.writer.write_all(&bytes).await.expect("write request");
    }

    async fn rpc(&mut self, value: Value) -> Value {
        self.send(value).await;
        self.read_line().await
    }

    async fn read_line(&mut self) -> Value {
        use tokio::io::AsyncBufReadExt as _;
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(5), self.reader.read_line(&mut line))
            .await
            .expect("response timed out")
            .expect("read response");
        assert!(read > 0, "server closed without a response");
        serde_json::from_str(&line).expect("response is one JSON value")
    }

    async fn finish(self) -> String {
        let Harness {
            mut writer,
            mut reader,
            task,
        } = self;
        writer.shutdown().await.expect("close stdin");
        drop(writer);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("server did not exit after stdin closed")
            .expect("server task panicked")
            .expect("server failed");
        use tokio::io::AsyncReadExt as _;
        let mut rest = String::new();
        reader
            .read_to_string(&mut rest)
            .await
            .expect("read remaining stdout");
        rest
    }
}

fn initialize(id: u64, version: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }
    })
}

fn tool_call(id: u64, name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    })
}

#[tokio::test]
async fn initialize_negotiates_protocol_version() {
    let mut harness = Harness::start(FakeBackend::listing());
    let older = harness.rpc(initialize(1, "2025-03-26")).await;
    assert_eq!(older["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(older["result"]["serverInfo"]["name"], "forge");

    let unknown = harness.rpc(initialize(2, "1999-01-01")).await;
    assert_eq!(
        unknown["result"]["protocolVersion"],
        LATEST_PROTOCOL_VERSION
    );
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn tools_list_has_pair_and_index_tools() {
    let mut harness = Harness::start(FakeBackend::listing());
    harness.rpc(initialize(1, "2025-11-25")).await;
    let list = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
        .await;
    let tools = list["result"]["tools"].as_array().expect("tools array");
    let names = tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "subagent_create",
            "subagent_wait",
            "subagent_send",
            "subagent_list",
            "subagent_interrupt",
            "subagent_close",
            "subagent_merge",
            "codegraph_explore",
            "forge_find",
            "forge_read",
            "forge_do",
            "forge_wait",
            "forge_batch",
        ]
    );
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn tools_list_role_enum_comes_from_pair() {
    let mut pair = builtin_recipes()[0].view();
    pair.roles.truncate(2);
    let expected = pair
        .roles
        .iter()
        .map(|role| role.id.as_str().to_owned())
        .collect::<Vec<_>>();
    let backend = FakeBackend::with_reply(HeadReply::Listed(HeadsView {
        pair: Some(pair),
        heads: vec![],
    }));
    let mut harness = Harness::start(backend);
    let list = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let create = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "subagent_create")
        .expect("create tool");
    let roles = create["inputSchema"]["properties"]["role"]["enum"]
        .as_array()
        .expect("role enum")
        .iter()
        .map(|role| role.as_str().expect("role string").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(roles, expected);
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn create_schema_has_no_engine_or_model() {
    let mut harness = Harness::start(FakeBackend::listing());
    let list = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let create = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "subagent_create")
        .expect("create tool");
    let properties = create["inputSchema"]["properties"]
        .as_object()
        .expect("properties");
    assert!(properties.contains_key("role"));
    assert!(properties.contains_key("brief"));
    assert!(!properties.contains_key("engine"));
    assert!(!properties.contains_key("model"));
    assert!(!properties.contains_key("effort"));
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn call_forwards_to_daemon_and_maps_errors() {
    let backend = FakeBackend::listing();
    let mut harness = Harness::start(backend.clone());

    let listed = harness.rpc(tool_call(1, "subagent_list", json!({}))).await;
    assert_eq!(listed["result"]["isError"], false);
    let text = listed["result"]["content"][0]["text"]
        .as_str()
        .expect("text result");
    assert!(text.contains("\"listed\""), "{text}");

    backend.set_error("pair allows 2 heads; wait or close one");
    let created = harness
        .rpc(tool_call(
            2,
            "subagent_create",
            json!({"role": "worker", "brief": "fix the test"}),
        ))
        .await;
    assert!(
        created.get("error").is_none(),
        "daemon failure must not be a protocol error"
    );
    assert_eq!(created["result"]["isError"], true);
    assert!(
        created["result"]["content"][0]["text"]
            .as_str()
            .expect("error text")
            .contains("pair allows 2 heads")
    );

    assert_eq!(
        backend.calls(),
        vec![
            HeadCall::List,
            HeadCall::Create(CreateHead {
                role: "worker".try_into().expect("role"),
                brief: "fix the test".to_owned(),
                name: None,
            }),
        ]
    );
    assert_eq!(harness.finish().await, "");
}

#[test]
fn wait_is_capped_below_tool_timeout() {
    assert_eq!(clamp_wait_budget(None, 55), 45);
    assert_eq!(clamp_wait_budget(Some(12), 55), 12);
    assert_eq!(clamp_wait_budget(Some(3600), 55), 55);
    let call = head_call_from_tool(
        "subagent_wait",
        json!({"mode": "any", "budget_s": 3600}),
        55,
    )
    .expect("wait call");
    assert_eq!(
        call,
        HeadCall::Wait(WaitHeads {
            ids: None,
            mode: WaitMode::Any,
            budget_s: Some(55),
        })
    );

    let timeout_reply = HeadReply::Waited(WaitResult {
        settled: vec![],
        pending: vec![HeadId(1)],
        timed_out: true,
        notices: vec![],
    });
    let text = reply_text(&timeout_reply).expect("wait reply text");
    let payload: Value = serde_json::from_str(&text).expect("wait text is json");
    assert!(
        payload["message"]
            .as_str()
            .expect("message")
            .contains("still running")
    );
}

#[tokio::test]
async fn explore_tool_listed_for_index_cap() {
    let backend = FakeBackend::listing().with_scope(McpScope::index_only());
    let mut harness = Harness::start(backend);
    let list = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 6);
    assert_eq!(tools[0]["name"], "codegraph_explore");
    assert_eq!(tools[1]["name"], "forge_find");
    let properties = tools[0]["inputSchema"]["properties"]
        .as_object()
        .expect("explore properties");
    assert!(properties.contains_key("query"));
    assert!(!properties.contains_key("projectPath"));
    assert!(!properties.contains_key("project"));
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn subagent_tools_hidden_without_pair_cap() {
    let backend = FakeBackend::listing().with_scope(McpScope::index_only());
    let mut harness = Harness::start(backend.clone());
    let list = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let names = list["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect::<Vec<_>>();
    assert!(!names.iter().any(|name| name.starts_with("subagent_")));

    let called = harness.rpc(tool_call(2, "subagent_list", json!({}))).await;
    assert_eq!(called["result"]["isError"], true);
    assert!(
        called["result"]["content"][0]["text"]
            .as_str()
            .expect("error text")
            .contains("unknown tool")
    );
    assert!(
        backend.calls().is_empty(),
        "hidden head tool reached daemon"
    );
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn explore_when_off_returns_install_hint() {
    let backend = FakeBackend::listing().with_scope(McpScope::index_only());
    backend.set_index_reply(Err(IndexError::NotInstalled));
    let mut harness = Harness::start(backend.clone());
    let called = harness
        .rpc(tool_call(
            1,
            "codegraph_explore",
            json!({"query": "who owns indexing?"}),
        ))
        .await;
    assert_eq!(called["result"]["isError"], true);
    let text = called["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    assert!(text.contains("status chip"), "{text}");
    assert!(text.contains("forge index install --dest <dir>"), "{text}");
    assert_eq!(
        backend.index_calls(),
        vec![IndexCall::Explore {
            query: "who owns indexing?".try_into().expect("query"),
        }]
    );
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn tools_list_full_vs_readonly_access() {
    for (access, mutating) in [
        (BrowserAccess::Full, true),
        (BrowserAccess::ReadOnly, false),
    ] {
        let backend =
            FakeBackend::listing().with_scope(McpScope::index_only().with_browser(access));
        let mut harness = Harness::start(backend);
        let list = harness
            .rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
            .await;
        let names = list["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect::<Vec<_>>();
        for read_only in [
            "browser_navigate",
            "browser_back",
            "browser_snapshot",
            "browser_wait_for",
            "browser_assert",
            "browser_screenshot",
            "browser_console",
            "browser_network",
            "browser_set_device",
            "browser_close",
        ] {
            assert!(names.contains(&read_only), "{access:?} lacks {read_only}");
        }
        assert_eq!(names.contains(&"browser_click"), mutating, "{access:?}");
        assert_eq!(names.contains(&"browser_type"), mutating, "{access:?}");
        assert_eq!(names.contains(&"browser_press_key"), mutating, "{access:?}");
        assert!(
            !names.contains(&"browser_sign_in"),
            "NoSignIns has no labels, so sign-in is hidden"
        );
        assert_eq!(harness.finish().await, "");
    }
}

#[tokio::test]
async fn closed_window_error_asks_to_open_forge() {
    let backend =
        FakeBackend::listing().with_scope(McpScope::index_only().with_browser(BrowserAccess::Full));
    backend.set_browser_reply(Err(BrowserError::NoWindow));
    let mut harness = Harness::start(backend);
    let called = harness
        .rpc(tool_call(
            1,
            "browser_navigate",
            json!({"url":"https://example.com"}),
        ))
        .await;
    assert_eq!(called["result"]["isError"], true);
    let text = called["result"]["content"][0]["text"]
        .as_str()
        .expect("error text");
    assert!(text.contains("Open Forge to use the browser"), "{text}");
    assert!(!text.contains("Chrome"), "{text}");
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn browser_close_takes_no_arguments_and_reaches_the_backend() {
    let backend = FakeBackend::listing()
        .with_scope(McpScope::index_only().with_browser(BrowserAccess::ReadOnly));
    backend.set_browser_reply(Ok(BrowserReply::Text {
        text: "Closed this session's browser tab.".into(),
        note: None,
    }));
    let mut harness = Harness::start(backend.clone());
    let refused = harness
        .rpc(tool_call(1, "browser_close", json!({"tab": 4})))
        .await;
    assert!(
        refused.get("error").is_some() || refused["result"]["isError"] == true,
        "no tab id is accepted: {refused}"
    );
    let called = harness.rpc(tool_call(2, "browser_close", json!({}))).await;
    assert_eq!(called["result"]["isError"], false, "{called}");
    assert_eq!(backend.browser_calls(), vec![BrowserCall::Close]);
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn screenshot_reply_has_image_block_and_path() {
    let backend =
        FakeBackend::listing().with_scope(McpScope::index_only().with_browser(BrowserAccess::Full));
    backend.set_browser_reply(Ok(BrowserReply::Shot {
        png_path: std::path::PathBuf::from("shots/one.png"),
        png: b"png-bytes".to_vec(),
    }));
    let mut harness = Harness::start(backend.clone());
    let called = harness
        .rpc(tool_call(
            1,
            "browser_screenshot",
            json!({"full_page":true}),
        ))
        .await;
    assert_eq!(called["result"]["isError"], false);
    let content = called["result"]["content"].as_array().expect("content");
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mimeType"], "image/png");
    assert!(content[0]["data"].as_str().expect("image data").len() > 8);
    assert_eq!(content[1]["type"], "text");
    assert!(
        content[1]["text"]
            .as_str()
            .expect("path text")
            .contains("shots/one.png")
    );
    assert_eq!(
        backend.browser_calls(),
        vec![BrowserCall::Screenshot { full_page: true }]
    );
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn stdout_carries_only_frames() {
    let mut harness = Harness::start(FakeBackend::listing());
    let first = harness.rpc(initialize(1, "2025-06-18")).await;
    harness
        .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    let second = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}))
        .await;
    for frame in [first, second] {
        assert_eq!(frame["jsonrpc"], "2.0");
        assert!(frame.get("id").is_some());
        assert!(frame.get("result").is_some() || frame.get("error").is_some());
    }
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn exits_when_stdin_closes() {
    let harness = Harness::start(FakeBackend::listing());
    assert_eq!(harness.finish().await, "");
}

#[tokio::test]
async fn unknown_method_is_jsonrpc_error() {
    let mut harness = Harness::start(FakeBackend::listing());
    let response = harness
        .rpc(json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"}))
        .await;
    assert_eq!(response["error"]["code"], -32601);
    assert_eq!(harness.finish().await, "");
}

#[test]
fn tool_args_roundtrip_every_tool() {
    let cases = [
        (
            "subagent_create",
            json!({"role": "worker", "brief": "do it", "name": "worker-one"}),
        ),
        (
            "subagent_wait",
            json!({"ids": [1, 2], "mode": "all", "budget_s": 10}),
        ),
        ("subagent_send", json!({"head": 1, "message": "continue"})),
        ("subagent_list", json!({})),
        ("subagent_interrupt", json!({"head": 1})),
        ("subagent_close", json!({"head": 1, "discard": true})),
        ("subagent_merge", json!({"head": 1})),
    ];
    for (name, arguments) in cases {
        let call = head_call_from_tool(name, arguments.clone(), 55)
            .unwrap_or_else(|err| panic!("{name} did not parse: {err}"));
        match (name, call) {
            ("subagent_create", HeadCall::Create(create)) => {
                assert_eq!(create.role.as_str(), "worker");
                assert_eq!(create.brief, "do it");
                assert_eq!(create.name.as_deref(), Some("worker-one"));
            }
            ("subagent_wait", HeadCall::Wait(wait)) => {
                assert_eq!(wait.ids, Some(vec![HeadId(1), HeadId(2)]));
                assert_eq!(wait.mode, WaitMode::All);
                assert_eq!(wait.budget_s, Some(10));
            }
            ("subagent_send", HeadCall::Send { head, message }) => {
                assert_eq!((head, message.as_str()), (HeadId(1), "continue"));
            }
            ("subagent_list", HeadCall::List) => {}
            ("subagent_interrupt", HeadCall::Interrupt { head }) => assert_eq!(head, HeadId(1)),
            ("subagent_close", HeadCall::Close { head, discard }) => {
                assert_eq!((head, discard), (HeadId(1), true));
            }
            ("subagent_merge", HeadCall::Merge { head }) => assert_eq!(head, HeadId(1)),
            other => panic!("unexpected parse {other:?}"),
        }
    }
}
