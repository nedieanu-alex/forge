#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use forge_core::SessionId;
use forge_core::hydra::{ENTRY_TOOLS, HeadCall, HeadReply, HeadsView, McpScope};
use forge_core::index::{IndexCall, IndexError, IndexReply};
use forge_core::surface::{ActOutcome, ReadOutcome, SurfaceError, SurfaceErrorCode, WaitOutcome};
use forge_mcp::{BoxFuture, ServerConfig, ToolBackend, ToolError, serve};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, split};

type WaitCall = (Vec<String>, Option<SessionId>, u32);

#[derive(Clone, Default)]
struct Log {
    acts: Arc<Mutex<Vec<(String, Value)>>>,
    reads: Arc<Mutex<Vec<(String, Value)>>>,
    waits: Arc<Mutex<Vec<WaitCall>>>,
}

#[derive(Clone)]
struct Fake {
    scope: McpScope,
    log: Log,
    act_error: Option<SurfaceError>,
}

impl Fake {
    fn new(scope: McpScope) -> Self {
        Fake {
            scope,
            log: Log::default(),
            act_error: None,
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

    fn act<'a>(
        &'a self,
        action: String,
        input: Value,
    ) -> BoxFuture<'a, Result<Result<ActOutcome, SurfaceError>, ToolError>> {
        Box::pin(async move {
            self.log.acts.lock().expect("lock").push((action, input));
            Ok(match &self.act_error {
                Some(err) => Err(err.clone()),
                None => Ok(ActOutcome {
                    text: "created session #43".to_owned(),
                    data: json!({"id": 43}),
                    undo: None,
                }),
            })
        })
    }

    fn read<'a>(
        &'a self,
        resource: String,
        params: Value,
    ) -> BoxFuture<'a, Result<Result<ReadOutcome, SurfaceError>, ToolError>> {
        Box::pin(async move {
            self.log
                .reads
                .lock()
                .expect("lock")
                .push((resource.clone(), params));
            Ok(Ok(ReadOutcome {
                text: format!("{resource} · rev 7"),
                data: json!({}),
                rev: 7,
                more: None,
            }))
        })
    }

    fn wait<'a>(
        &'a self,
        topics: Vec<String>,
        session: Option<SessionId>,
        budget_s: u32,
    ) -> BoxFuture<'a, Result<Result<WaitOutcome, SurfaceError>, ToolError>> {
        Box::pin(async move {
            self.log
                .waits
                .lock()
                .expect("lock")
                .push((topics, session, budget_s));
            Ok(Ok(WaitOutcome {
                lines: vec![],
                timed_out: true,
                rev: 7,
            }))
        })
    }
}

async fn rpc(backend: Fake, requests: Vec<Value>) -> Vec<Value> {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let task = tokio::spawn(serve(server, backend, ServerConfig::default()));
    let (read, mut writer) = split(client);
    let mut reader = BufReader::new(read);
    let mut answers = Vec::new();
    for request in requests {
        let mut bytes = serde_json::to_vec(&request).expect("encode");
        bytes.push(b'\n');
        writer.write_all(&bytes).await.expect("write");
        let mut line = String::new();
        reader.read_line(&mut line).await.expect("read");
        answers.push(serde_json::from_str(&line).expect("json"));
    }
    writer.shutdown().await.expect("close");
    task.await.expect("join").expect("serve");
    answers
}

async fn call_tool(backend: Fake, name: &str, arguments: Value) -> (bool, String) {
    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}
    });
    let answers = rpc(backend, vec![request]).await;
    let result = &answers[0]["result"];
    (
        result["isError"].as_bool().expect("isError"),
        result["content"][0]["text"]
            .as_str()
            .expect("text")
            .to_owned(),
    )
}

#[tokio::test]
async fn tools_list_always_has_the_five_entry_tools() {
    for scope in [McpScope::index_only(), McpScope::heads_and_index()] {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let answers = rpc(Fake::new(scope), vec![request]).await;
        let names: Vec<&str> = answers[0]["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for entry in ENTRY_TOOLS {
            assert!(names.contains(&entry), "{scope:?} lacks {entry}");
        }
        let mut listed = names.clone();
        let mut allowed = scope.tool_names();
        listed.sort_unstable();
        allowed.sort_unstable();
        assert_eq!(listed, allowed);
    }
}

#[tokio::test]
async fn forge_find_lines() {
    let backend = Fake::new(McpScope::index_only().with_build(true));
    let (error, text) = call_tool(backend, "forge_find", json!({"query": "session.create"})).await;
    assert!(!error);
    insta::assert_snapshot!(text);
}

#[tokio::test]
async fn forge_find_without_a_word_lists_features() {
    let (error, text) = call_tool(Fake::new(McpScope::index_only()), "forge_find", json!({})).await;
    assert!(!error, "{text}");
    let mut lines = text.lines();
    let head = lines.next().expect("head line");
    let (total, rest) = head.split_once(" entries in ").expect(head);
    let total: usize = total.parse().expect(head);
    let (features, rest) = rest.split_once(" features; ").expect(head);
    let features: usize = features.parse().expect(head);
    assert!(
        rest.starts_with("add a word, or forge_find(feature=\""),
        "{head}"
    );
    let mut names = Vec::new();
    let mut sum = 0;
    for line in lines {
        let (name, rest) = line.split_once(" (").expect(line);
        let (count, ids) = rest.split_once("): ").expect(line);
        let count: usize = count.parse().expect(line);
        let shown = ids.trim_end_matches(", …").split(", ").count();
        assert!(shown >= 1 && shown <= count.min(4), "{line}");
        assert_eq!(ids.ends_with(", …"), count > shown, "{line}");
        names.push(name);
        sum += count;
    }
    assert_eq!(names.len(), features, "{text}");
    assert_eq!(sum, total, "{text}");
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, names, "features are listed once, sorted");
    assert!(names.contains(&"sessions"), "{text}");
}

#[tokio::test]
async fn forge_find_marks_writes_needing_build() {
    let (_, plan) = call_tool(
        Fake::new(McpScope::index_only()),
        "forge_find",
        json!({"query": "session"}),
    )
    .await;
    assert!(plan.contains("[write · needs Build]"), "{plan}");
    let (_, build) = call_tool(
        Fake::new(McpScope::index_only().with_build(true)),
        "forge_find",
        json!({"query": "session"}),
    )
    .await;
    assert!(
        build.contains("[write]") && !build.contains("needs Build"),
        "{build}"
    );
}

#[tokio::test]
async fn forge_find_with_no_match_says_how_to_list_everything() {
    let (error, text) = call_tool(
        Fake::new(McpScope::index_only()),
        "forge_find",
        json!({"query": "zzz-nothing"}),
    )
    .await;
    assert!(!error);
    assert!(text.starts_with("0 matches"), "{text}");
}

#[tokio::test]
async fn forge_do_bad_input_shows_schema_and_example() {
    let backend = Fake::new(McpScope::index_only().with_build(true));
    let log = backend.log.clone();
    let (error, text) = call_tool(
        backend,
        "forge_do",
        json!({"action": "session.create", "input": {"titel": "x"}}),
    )
    .await;
    assert!(error);
    insta::assert_snapshot!(text);
    assert!(log.acts.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn forge_do_unknown_action_suggests_the_nearest() {
    let (error, text) = call_tool(
        Fake::new(McpScope::index_only()),
        "forge_do",
        json!({"action": "sesion.create"}),
    )
    .await;
    assert!(error);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(
        lines[0], "error unknown_action · no action `sesion.create`",
        "{text}"
    );
    let valid: Vec<&str> = lines[1]
        .strip_prefix("valid: ")
        .unwrap_or_else(|| panic!("{text}"))
        .split(", ")
        .collect();
    assert!(valid.contains(&"session.create"), "{text}");
    assert!(valid.len() <= 3, "{text}");
    assert_eq!(lines[2], "next: call forge_find to list ids", "{text}");
}

#[tokio::test]
async fn forge_do_and_read_forward_to_the_backend() {
    let backend = Fake::new(McpScope::index_only().with_build(true));
    let log = backend.log.clone();
    let (error, text) = call_tool(
        backend.clone(),
        "forge_do",
        json!({"action": "session.create"}),
    )
    .await;
    assert!(!error);
    assert_eq!(text, "created session #43");
    let (error, text) = call_tool(
        backend,
        "forge_read",
        json!({"resource": "sessions", "params": {"limit": 1}}),
    )
    .await;
    assert!(!error);
    assert_eq!(text, "sessions · rev 7");
    assert_eq!(
        log.acts.lock().expect("lock").as_slice(),
        [("session.create".to_owned(), json!({}))]
    );
    assert_eq!(
        log.reads.lock().expect("lock").as_slice(),
        [("sessions".to_owned(), json!({"limit": 1}))]
    );
}

#[tokio::test]
async fn forge_batch_stops_at_first_error() {
    let mut backend = Fake::new(McpScope::index_only().with_build(true));
    backend.act_error = Some(SurfaceError {
        code: SurfaceErrorCode::NotAllowed,
        message: "Plan and Ask turns only read; ask the user to switch to Build".to_owned(),
        valid: Vec::new(),
        example: None,
        next: None,
    });
    let log = backend.log.clone();
    let (error, text) = call_tool(
        backend,
        "forge_batch",
        json!({"steps": [
            {"read": "sessions"},
            {"do": "session.create"},
            {"read": "sessions", "params": {"limit": 1}}
        ]}),
    )
    .await;
    assert!(error);
    insta::assert_snapshot!(text);
    assert_eq!(log.reads.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn forge_batch_runs_every_step_in_order() {
    let backend = Fake::new(McpScope::index_only().with_build(true));
    let (error, text) = call_tool(
        backend,
        "forge_batch",
        json!({"steps": [{"read": "sessions"}, {"do": "session.create"}, {"read": "projects"}]}),
    )
    .await;
    assert!(!error);
    assert_eq!(
        text,
        "[1] sessions · rev 7\n[2] created session #43\n[3] projects · rev 7"
    );
}

#[tokio::test]
async fn forge_batch_rejects_more_than_10_steps() {
    let backend = Fake::new(McpScope::index_only());
    let log = backend.log.clone();
    let steps: Vec<Value> = (0..11).map(|_| json!({"read": "sessions"})).collect();
    let (error, text) = call_tool(backend, "forge_batch", json!({"steps": steps})).await;
    assert!(error);
    assert!(text.starts_with("error bad_input"), "{text}");
    assert!(log.reads.lock().expect("lock").is_empty());
}

#[tokio::test]
async fn forge_batch_needs_exactly_one_of_read_or_do() {
    let (error, text) = call_tool(
        Fake::new(McpScope::index_only()),
        "forge_batch",
        json!({"steps": [{"read": "sessions", "do": "session.create"}]}),
    )
    .await;
    assert!(error);
    assert!(text.contains("exactly one of"), "{text}");
}

#[tokio::test]
async fn forge_wait_clamps_budget() {
    for (asked, used) in [
        (json!(900), 55),
        (json!(0), 1),
        (json!(30), 30),
        (Value::Null, 45),
    ] {
        let backend = Fake::new(McpScope::index_only());
        let log = backend.log.clone();
        let mut arguments = json!({"topics": ["session.turn.ended"], "session": 42});
        if !asked.is_null() {
            arguments["budget_s"] = asked;
        }
        let (error, text) = call_tool(backend, "forge_wait", arguments).await;
        assert!(!error);
        assert_eq!(
            text,
            format!("no events in {used} s; call forge_wait again")
        );
        assert_eq!(
            log.waits.lock().expect("lock").as_slice(),
            [(
                vec!["session.turn.ended".to_owned()],
                Some(SessionId(42)),
                used
            )]
        );
    }
}

#[tokio::test]
async fn forge_wait_rejects_unknown_topics_and_empty_lists() {
    let backend = Fake::new(McpScope::index_only());
    let log = backend.log.clone();
    let (error, text) = call_tool(
        backend.clone(),
        "forge_wait",
        json!({"topics": ["turn.ended"]}),
    )
    .await;
    assert!(error);
    assert!(text.starts_with("error unknown_topic"), "{text}");
    let (error, _) = call_tool(backend, "forge_wait", json!({"topics": []})).await;
    assert!(error);
    assert!(log.waits.lock().expect("lock").is_empty());
}
