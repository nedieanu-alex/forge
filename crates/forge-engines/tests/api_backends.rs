//! Tests for SSE decoding, API-key backends, the Ollama backend and secret hygiene.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use forge_core::engine::{EngineErrorKind, EngineEvent, EngineKind, TurnEnd};
use forge_engines::api_key::ApiKey;
use forge_engines::backend::{EngineBackend, TimeoutPolicy, TurnMode, TurnRequest};
use forge_engines::backend_anthropic::AnthropicBackend;
use forge_engines::backend_ollama::OllamaBackend;
use forge_engines::backend_openai::OpenAiBackend;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const ANTHROPIC_FIXTURE: &str = include_str!("fixtures/api/anthropic_messages.sse");
const OPENAI_FIXTURE: &str = include_str!("fixtures/api/openai_chat.sse");
const OLLAMA_FIXTURE: &str = include_str!("fixtures/api/ollama_chat.ndjson");
const FAKE_KEY: &str = "sk-test-NOT-A-KEY";

fn request(prompt: &str) -> TurnRequest {
    TurnRequest {
        prompt: prompt.to_string(),
        model: None,
        resume: None,
        mode: TurnMode::ReadOnly,
        effort: None,
        mcp: None,
        timeouts: TimeoutPolicy {
            idle: Duration::from_millis(700),
            ceiling: Duration::from_secs(4),
            kill_grace: Duration::from_millis(20),
        },
        acp: None,
    }
}

#[derive(Clone)]
struct MockResponse {
    status: u16,
    reason: &'static str,
    content_type: &'static str,
    chunks: Vec<Vec<u8>>,
    hold_open: bool,
}

impl MockResponse {
    fn body(status: u16, reason: &'static str, content_type: &'static str, body: &str) -> Self {
        MockResponse {
            status,
            reason,
            content_type,
            chunks: vec![body.as_bytes().to_vec()],
            hold_open: false,
        }
    }

    fn sse(body: &str) -> Self {
        Self::body(200, "OK", "text/event-stream", body)
    }

    fn ndjson(body: &str) -> Self {
        Self::body(200, "OK", "application/x-ndjson", body)
    }

    fn chunked(mut self, chunk_size: usize) -> Self {
        let body = self.chunks.concat();
        self.chunks = body
            .chunks(chunk_size)
            .map(|chunk| chunk.to_vec())
            .collect();
        self
    }

    fn hold_open(mut self) -> Self {
        self.hold_open = true;
        self
    }
}

struct MockServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
}

impl MockServer {
    async fn start(response: MockResponse) -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("mock server addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let task_hits = Arc::clone(&hits);
        tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    return;
                };
                let conn_response = response.clone();
                let conn_hits = Arc::clone(&task_hits);
                tokio::spawn(async move {
                    handle_connection(socket, conn_response, conn_hits).await;
                });
            }
        });
        MockServer { addr, hits }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

fn expected_request_len(received: &[u8]) -> Option<usize> {
    let header_end = received
        .windows(4)
        .position(|window| window == b"\r\n\r\n")?
        + 4;
    let header = String::from_utf8_lossy(&received[..header_end]);
    let content_length = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    Some(header_end + content_length)
}

async fn read_request(socket: &mut TcpStream) -> String {
    let mut received = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        if expected_request_len(&received).is_some_and(|needed| received.len() >= needed) {
            break;
        }
        let Ok(read) = socket.read(&mut buf).await else {
            break;
        };
        if read == 0 {
            break;
        }
        received.extend_from_slice(&buf[..read]);
        if received.len() > 1024 * 1024 {
            break;
        }
    }
    String::from_utf8_lossy(&received).into_owned()
}

async fn handle_connection(mut socket: TcpStream, response: MockResponse, hits: Arc<AtomicUsize>) {
    hits.fetch_add(1, Ordering::SeqCst);
    let _request = read_request(&mut socket).await;

    let body_len: usize = response.chunks.iter().map(Vec::len).sum();
    let advertised_len = if response.hold_open {
        body_len + 1024 * 1024
    } else {
        body_len
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\ncontent-type: {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        response.status, response.reason, response.content_type, advertised_len
    );
    if socket.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    for chunk in response.chunks {
        if socket.write_all(&chunk).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    if response.hold_open {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
}

async fn wait_for_hits(server: &MockServer, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while server.hits() < expected {
        assert!(Instant::now() < deadline, "mock server saw no request");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn collect_events(turn: &mut forge_engines::backend::Turn) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Some(event) = turn.next_event().await {
        let terminal = matches!(event, EngineEvent::Exited { .. });
        events.push(event);
        if terminal {
            break;
        }
    }
    events
}

async fn collect_events_within(
    turn: &mut forge_engines::backend::Turn,
    duration: Duration,
) -> Vec<EngineEvent> {
    tokio::time::timeout(duration, collect_events(turn))
        .await
        .expect("turn event stream timed out")
}

fn terminal_outcome(events: &[EngineEvent]) -> TurnEnd {
    events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Exited { outcome } => Some(*outcome),
            _ => None,
        })
        .expect("turn has a terminal event")
}

fn anthropic(endpoint: String) -> AnthropicBackend {
    AnthropicBackend::with_endpoint(
        ApiKey::explicit(FAKE_KEY),
        "claude-haiku-4-5-20251001".to_string(),
        &endpoint,
    )
    .expect("construct anthropic backend")
}

fn openai(endpoint: String) -> OpenAiBackend {
    OpenAiBackend::with_endpoint(
        ApiKey::explicit(FAKE_KEY),
        "gpt-4o-mini".to_string(),
        &endpoint,
    )
    .expect("construct openai backend")
}

fn ollama(endpoint: String) -> OllamaBackend {
    OllamaBackend::with_endpoint("llama3.2".to_string(), &endpoint).expect("construct ollama")
}

#[tokio::test]
async fn sse_events_split_across_network_chunks() {
    let server = MockServer::start(MockResponse::sse(OPENAI_FIXTURE).chunked(7)).await;
    let backend = openai(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::TextFinal { text } if text == "pong"
        )),
        "split SSE chunks must assemble the same final text: {events:?}"
    );
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::Completed { exit_code: None }
    );
}

#[tokio::test]
async fn sse_done_frame_ends_stream() {
    let response = MockResponse::sse("data: [DONE]\n\n").hold_open();
    let server = MockServer::start(response).await;
    let backend = openai(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(2)).await;
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::Completed { exit_code: None }
    );
}

#[tokio::test]
async fn anthropic_fixture_stream_parses_snapshot() {
    let server = MockServer::start(MockResponse::sse(ANTHROPIC_FIXTURE)).await;
    let backend = anthropic(server.url());
    let mut turn = backend
        .start_turn(request("say hello"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    insta::assert_json_snapshot!(events);
}

#[tokio::test]
async fn openai_fixture_stream_parses_snapshot() {
    let server = MockServer::start(MockResponse::sse(OPENAI_FIXTURE)).await;
    let backend = openai(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    insta::assert_json_snapshot!(events);
}

#[tokio::test]
async fn ollama_ndjson_stream_parses_snapshot() {
    let server = MockServer::start(MockResponse::ndjson(OLLAMA_FIXTURE)).await;
    let backend = ollama(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    insta::assert_json_snapshot!(events);
}

#[tokio::test]
async fn api_and_ollama_backends_are_dyn_backend_objects() {
    let endpoint = "http://127.0.0.1:9".to_string();
    let backends: Vec<Box<dyn EngineBackend>> = vec![
        Box::new(anthropic(endpoint.clone())),
        Box::new(openai(endpoint.clone())),
        Box::new(ollama(endpoint)),
    ];
    assert_eq!(backends[0].kind(), EngineKind::AnthropicApi);
    assert_eq!(backends[1].kind(), EngineKind::OpenAiApi);
    assert_eq!(backends[2].kind(), EngineKind::Ollama);
    for backend in backends {
        assert!(backend.capabilities().streaming_text);
        assert!(backend.capabilities().usage);
        assert!(!backend.capabilities().exact_cost);
        assert!(!backend.capabilities().resume);
    }
}

#[tokio::test]
async fn backend_construction_makes_no_network_call() {
    let server = MockServer::start(MockResponse::sse(OPENAI_FIXTURE)).await;
    let endpoint = server.url();
    let _anthropic = anthropic(endpoint.clone());
    let _openai = openai(endpoint.clone());
    let _ollama = ollama(endpoint);
    assert_eq!(
        server.hits(),
        0,
        "constructors must not perform network I/O"
    );
}

#[test]
fn api_key_debug_and_error_do_not_leak_key() {
    let key = ApiKey::explicit(FAKE_KEY);
    let debug = format!("{key:?}");
    let display = format!("{key}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains(FAKE_KEY));
    assert!(!display.contains(FAKE_KEY));

    let err = AnthropicBackend::with_endpoint(key, "model".to_string(), "not a url")
        .err()
        .expect("invalid endpoint fails construction");
    let message = err.to_string();
    assert!(!message.contains(FAKE_KEY));
    assert!(!message.to_ascii_lowercase().contains("authorization"));
}

#[tokio::test]
async fn http_error_never_contains_authorization_header_or_key() {
    let server = MockServer::start(MockResponse::body(
        401,
        "Unauthorized",
        "application/json",
        r#"{"error":{"message":"bad credential"}}"#,
    ))
    .await;
    let backend = anthropic(server.url());
    let mut turn = backend
        .start_turn(request("say hello"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    let rendered = format!("{events:?}");
    assert!(!rendered.contains(FAKE_KEY), "{rendered}");
    assert!(
        !rendered.to_ascii_lowercase().contains("authorization"),
        "{rendered}"
    );
    assert_eq!(server.hits(), 1);
}

#[tokio::test]
async fn anthropic_auth_error_maps_to_auth_kind() {
    let server = MockServer::start(MockResponse::body(
        401,
        "Unauthorized",
        "application/json",
        "{}",
    ))
    .await;
    let backend = anthropic(server.url());
    let mut turn = backend
        .start_turn(request("say hello"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Error {
                kind: EngineErrorKind::Auth,
                recoverable: false,
                ..
            }
        )),
        "auth failure must be a typed nonrecoverable error: {events:?}"
    );
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::Failed {
            kind: EngineErrorKind::Auth
        }
    );
}

#[tokio::test]
async fn openai_rate_limit_maps_to_rate_limited_kind() {
    let server = MockServer::start(MockResponse::body(
        429,
        "Too Many Requests",
        "application/json",
        "{}",
    ))
    .await;
    let backend = openai(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(5)).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::Error {
                kind: EngineErrorKind::RateLimited,
                recoverable: false,
                ..
            }
        )),
        "rate limit must be a typed nonrecoverable error: {events:?}"
    );
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::Failed {
            kind: EngineErrorKind::RateLimited
        }
    );
}

#[test]
fn ollama_non_loopback_endpoint_is_rejected() {
    for endpoint in [
        "http://example.com:11434",
        "http://8.8.8.8:11434",
        "http://[2001:4860:4860::8888]:11434",
    ] {
        assert!(
            OllamaBackend::with_endpoint("llama3.2".to_string(), endpoint).is_err(),
            "{endpoint} must be rejected"
        );
    }
}

#[test]
fn ollama_localhost_and_loopback_ip_are_accepted() {
    for endpoint in [
        "http://localhost:11434",
        "http://127.0.0.1:11434",
        "http://127.0.0.2:11434",
        "http://[::1]:11434",
    ] {
        assert!(
            OllamaBackend::with_endpoint("llama3.2".to_string(), endpoint).is_ok(),
            "{endpoint} must be accepted"
        );
    }
}

#[tokio::test]
async fn interrupt_cancels_http_stream_and_exits_once() {
    let first = "{\"model\":\"llama3.2\",\"message\":{\"role\":\"assistant\",\"content\":\"po\"},\"done\":false}\n";
    let response = MockResponse::ndjson(first).hold_open();
    let server = MockServer::start(response).await;
    let backend = ollama(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    wait_for_hits(&server, 1).await;
    let control = turn.control();
    control.interrupt();
    control.interrupt();
    let started = Instant::now();
    let events = collect_events_within(&mut turn, Duration::from_secs(2)).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "interrupt must not wait for the held HTTP response"
    );
    let terminal_count = events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Exited { .. }))
        .count();
    assert_eq!(terminal_count, 1, "{events:?}");
    assert_eq!(terminal_outcome(&events), TurnEnd::Interrupted);
}

#[tokio::test]
async fn idle_timeout_ends_http_turn_once() {
    let server = MockServer::start(MockResponse::ndjson("").hold_open()).await;
    let backend = ollama(server.url());
    let mut req = request("say pong");
    req.timeouts.idle = Duration::from_millis(80);
    req.timeouts.ceiling = Duration::from_secs(2);
    let mut turn = backend.start_turn(req).await.expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(2)).await;
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::TimedOut {
            kind: forge_core::engine::TimeoutKind::Idle
        }
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::Exited { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn ceiling_timeout_ends_http_turn_once() {
    let server = MockServer::start(MockResponse::ndjson("").hold_open()).await;
    let backend = ollama(server.url());
    let mut req = request("say pong");
    req.timeouts.idle = Duration::from_secs(2);
    req.timeouts.ceiling = Duration::from_millis(80);
    let mut turn = backend.start_turn(req).await.expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(2)).await;
    assert_eq!(
        terminal_outcome(&events),
        TurnEnd::TimedOut {
            kind: forge_core::engine::TimeoutKind::Ceiling
        }
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, EngineEvent::Exited { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn wait_completes_and_events_remain_drainable() {
    let server = MockServer::start(MockResponse::ndjson(OLLAMA_FIXTURE)).await;
    let backend = ollama(server.url());
    let mut turn = backend
        .start_turn(request("say pong"))
        .await
        .expect("start turn");
    let end = tokio::time::timeout(Duration::from_secs(2), turn.wait())
        .await
        .expect("wait timed out")
        .expect("turn outcome");
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    let events = collect_events_within(&mut turn, Duration::from_secs(2)).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            EngineEvent::TextFinal { text } if text == "pong"
        )),
        "events stayed drainable after wait: {events:?}"
    );
    assert_eq!(terminal_outcome(&events), end);
}

#[tokio::test]
#[ignore = "uses a real Anthropic API key and network"]
async fn anthropic_live_smoke_requires_env_key() {
    if std::env::var_os("ANTHROPIC_API_KEY").is_none() {
        return;
    }
    let backend =
        AnthropicBackend::from_env("claude-haiku-4-5-20251001").expect("backend from env");
    let mut turn = backend
        .start_turn(request("Reply with pong only."))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(60)).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::TextFinal { .. }))
    );
    assert!(matches!(
        terminal_outcome(&events),
        TurnEnd::Completed { .. }
    ));
}

#[tokio::test]
#[ignore = "uses a real OpenAI API key and network"]
async fn openai_live_smoke_requires_env_key() {
    if std::env::var_os("OPENAI_API_KEY").is_none() {
        return;
    }
    let backend = OpenAiBackend::from_env("gpt-4o-mini").expect("backend from env");
    let mut turn = backend
        .start_turn(request("Reply with pong only."))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(60)).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::TextFinal { .. }))
    );
    assert!(matches!(
        terminal_outcome(&events),
        TurnEnd::Completed { .. }
    ));
}

#[tokio::test]
#[ignore = "uses a real local Ollama server"]
async fn ollama_live_smoke_requires_local_server() {
    if std::env::var_os("FORGE_OLLAMA_LIVE").is_none() {
        return;
    }
    let backend = OllamaBackend::new("llama3.2").expect("ollama backend");
    let mut turn = backend
        .start_turn(request("Reply with pong only."))
        .await
        .expect("start turn");
    let events = collect_events_within(&mut turn, Duration::from_secs(60)).await;
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::TextFinal { .. }))
    );
    assert!(matches!(
        terminal_outcome(&events),
        TurnEnd::Completed { .. }
    ));
}
