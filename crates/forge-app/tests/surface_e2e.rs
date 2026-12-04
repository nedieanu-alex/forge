#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread;
use std::time::Duration;

use forge_core::agent::{AgentMode, StartTurn};
use forge_core::engine::{Capabilities, EngineEvent, EngineKind, EngineSessionId, TurnEnd};
use forge_core::hydra::ENTRY_TOOLS;
use forge_core::ipc::EngineInfo;
use forge_daemon::client::{Client, ClientError};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_daemon::{DaemonConfig, serve};
use forge_engines::backend::{BoxFuture, McpAttach, TurnRequest};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
use forge_store::{SqliteStore, Store};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

const CAPS: Capabilities = Capabilities {
    streaming_text: true,
    thinking: true,
    tool_calls: true,
    usage: true,
    exact_cost: true,
    resume: true,
    plan_usage: false,
    effort: true,
};

fn forge() -> &'static str {
    env!("CARGO_BIN_EXE_forge")
}

fn scratch_base() -> PathBuf {
    #[cfg(windows)]
    let root = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&root).expect("create scratch root");
    root
}

#[derive(Debug, Default)]
struct Holding {
    requests: Mutex<Vec<TurnRequest>>,
    interrupted: Arc<AtomicBool>,
}

struct HoldInterrupt(Arc<AtomicBool>);

impl TurnInterrupt for HoldInterrupt {
    fn interrupt(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl TurnDriver for Holding {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            vec![EngineInfo {
                kind: EngineKind::Claude,
                command: "fake".into(),
                installed: true,
                version: Some("1".into()),
                capabilities: CAPS,
                models: Vec::new(),
                models_source: None,
                model_choices: Vec::new(),
                acp: None,
            }]
        })
    }

    fn start_turn<'a>(
        &'a self,
        _project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            self.requests.lock().expect("requests lock").push(req);
            let (tx, rx) = mpsc::channel(8);
            let flag = Arc::clone(&self.interrupted);
            let interrupt: Arc<dyn TurnInterrupt> = Arc::new(HoldInterrupt(Arc::clone(&flag)));
            tokio::spawn(async move {
                let _ = tx
                    .send(EngineEvent::SessionStarted {
                        engine,
                        session_id: EngineSessionId::new("engine-session-1"),
                        resume: None,
                        model: None,
                    })
                    .await;
                while !flag.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                let _ = tx
                    .send(EngineEvent::Exited {
                        outcome: TurnEnd::Interrupted,
                    })
                    .await;
            });
            Ok(DrivenTurn {
                events: rx,
                interrupt,
            })
        })
    }
}

struct McpClient {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: std_mpsc::Receiver<Result<String, std::io::Error>>,
    reader: Option<thread::JoinHandle<()>>,
    next_id: u64,
}

impl McpClient {
    fn start(attach: &McpAttach) -> Result<Self, String> {
        let data = DataDir::from_flag(&attach.data_dir).map_err(|err| err.to_string())?;
        let fence = ProcessFence::for_data(&data).map_err(|err| err.to_string())?;
        let mut cmd = fence.command(forge());
        cmd.args(attach.server_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("spawn forge mcp-serve: {err}"))?;
        let stdin = child.stdin.take().ok_or("mcp stdin was not piped")?;
        let stdout = child.stdout.take().ok_or("mcp stdout was not piped")?;
        let (tx, rx) = std_mpsc::channel();
        let reader = thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match stdout.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if tx.send(Ok(line.trim_end().to_owned())).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        break;
                    }
                }
            }
        });
        Ok(McpClient {
            child: Some(child),
            stdin: Some(stdin),
            lines: rx,
            reader: Some(reader),
            next_id: 0,
        })
    }

    fn write(&mut self, value: Value) -> Result<(), String> {
        let stdin = self.stdin.as_mut().ok_or("mcp stdin is closed")?;
        let mut bytes = serde_json::to_vec(&value).map_err(|err| err.to_string())?;
        bytes.push(b'\n');
        stdin
            .write_all(&bytes)
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("write mcp frame: {err}"))
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| "mcp response timed out".to_owned())?
            .map_err(|err| format!("read mcp frame: {err}"))?;
        let response: Value =
            serde_json::from_str(&line).map_err(|err| format!("not json: {err}: {line}"))?;
        if response["id"] != id {
            return Err(format!("mcp response id mismatch: {response}"));
        }
        if let Some(error) = response.get("error") {
            return Err(format!("mcp protocol error: {error}"));
        }
        Ok(response["result"].clone())
    }

    fn initialize(&mut self) -> Result<(), String> {
        self.rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "forge-surface-e2e", "version": "0"}
            }),
        )?;
        self.write(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Result<String, String> {
        let result = self.rpc("tools/call", json!({"name": name, "arguments": arguments}))?;
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("tool {name} returned no text: {result}"))?;
        if result["isError"].as_bool().unwrap_or(false) {
            return Err(format!("{name}: {text}"));
        }
        Ok(text.to_owned())
    }

    fn shutdown(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            for _ in 0..80 {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => thread::sleep(Duration::from_millis(25)),
                }
            }
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Transcript {
    tool_names: Vec<String>,
    find: String,
    first_sessions: String,
    created: String,
    second_sessions: String,
}

fn scripted_agent(attach: &McpAttach) -> Result<Transcript, String> {
    let mut mcp = McpClient::start(attach)?;
    mcp.initialize()?;
    let listed = mcp.rpc("tools/list", json!({}))?;
    let tool_names = listed["tools"]
        .as_array()
        .ok_or("tools/list has no tools array")?
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    let find = mcp.tool("forge_find", json!({"query": "session"}))?;
    let first_sessions = mcp.tool("forge_read", json!({"resource": "sessions"}))?;
    let created = mcp.tool("forge_do", json!({"action": "session.create"}))?;
    let second_sessions = mcp.tool("forge_read", json!({"resource": "sessions"}))?;
    mcp.shutdown();
    Ok(Transcript {
        tool_names,
        find,
        first_sessions,
        created,
        second_sessions,
    })
}

fn session_rows(text: &str) -> usize {
    text.lines().filter(|line| line.starts_with('#')).count()
}

async fn wait_ready(data: &DataDir) {
    for _ in 0..200 {
        match Client::connect(data, "surface-e2e-ready").await {
            Ok(_) => return,
            Err(ClientError::NotRunning) => tokio::time::sleep(Duration::from_millis(25)).await,
            Err(err) => panic!("daemon readiness probe failed: {err}"),
        }
    }
    panic!("daemon never became ready");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scripted_agent_lists_catalogue_reads_sessions_and_creates_one() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let case = scratch_base().join(format!(
        "surface-e2e-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let root = case.join("repo");
    std::fs::create_dir_all(&root).expect("create project root");
    let data = DataDir::from_flag(&case.join("data")).expect("data dir");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("open store"));
    let driver = Arc::new(Holding::default());
    let mut config = DaemonConfig::new(data.clone());
    config.idle_exit = None;
    config.turn_driver = Some(driver.clone());
    let (stop, stop_rx) = oneshot::channel();
    let serve_store: Arc<dyn Store> = store.clone();
    let task = tokio::spawn(serve(config, serve_store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;

    let client = Client::connect(&data, "surface-e2e-ui")
        .await
        .expect("connect UI client");
    let (project, _) = client.open_project(&root).await.expect("open project");
    let session = client
        .create_session(project.id)
        .await
        .expect("create session");
    let turn = client
        .start_turn(StartTurn {
            session: session.session.id,
            prompt: "E2E_SURFACE".to_owned(),
            mode: AgentMode::Build,
            engine: EngineKind::Claude,
            model: None,
            effort: None,
            attachments: Vec::new(),
            approves_plan: None,
            acp: None,
        })
        .await
        .expect("start turn");

    let request = driver
        .requests
        .lock()
        .expect("requests lock")
        .first()
        .cloned()
        .expect("the daemon recorded the turn request");
    let attach = request.mcp.clone().expect("the turn carries an MCP attach");
    assert!(
        request.prompt.starts_with("[forge] project"),
        "primer missing: {}",
        request.prompt
    );
    assert!(request.prompt.contains("forge_find(\"word\")"));
    assert!(request.prompt.ends_with("E2E_SURFACE"));

    let transcript = tokio::task::spawn_blocking(move || scripted_agent(&attach))
        .await
        .expect("script task")
        .expect("scripted agent");

    for tool in ENTRY_TOOLS {
        assert!(
            transcript.tool_names.iter().any(|name| name == tool),
            "tools/list lacks {tool}: {:?}",
            transcript.tool_names
        );
    }
    assert!(
        transcript.find.contains("session.create"),
        "{}",
        transcript.find
    );
    assert!(transcript.find.contains("sessions"), "{}", transcript.find);
    assert_eq!(
        session_rows(&transcript.first_sessions),
        1,
        "{}",
        transcript.first_sessions
    );
    assert!(
        transcript.created.starts_with("created session #"),
        "{}",
        transcript.created
    );
    assert_eq!(
        session_rows(&transcript.second_sessions),
        2,
        "{}",
        transcript.second_sessions
    );

    client.interrupt_turn(turn).await.expect("interrupt turn");
    drop(client);
    let _ = stop.send(());
    task.await
        .expect("daemon task panicked")
        .expect("daemon failed");
}
