#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg_attr(not(feature = "dev-ui-drive"), allow(dead_code, unused_imports))]

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread;
use std::time::Duration;

use forge_core::ProjectId;
use forge_core::agent::{AgentMode, StartTurn};
use forge_core::engine::{Capabilities, EngineEvent, EngineKind, EngineSessionId, TurnEnd};
use forge_core::ipc::EngineInfo;
use forge_daemon::client::{Client, ClientError};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_daemon::{DaemonConfig, serve};
use forge_engines::backend::{BoxFuture, McpAttach, TurnRequest};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
use forge_store::{SqliteStore, Store};
use forge_ui::Shell;
use forge_ui::drive::{Drivable, DriveContext, HeadlessWindow};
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
                "clientInfo": {"name": "forge-ui-e2e", "version": "0"}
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

struct Hosted {
    shell: Shell,
    project: ProjectId,
}

impl Drivable for Hosted {
    fn show(&mut self, ui: &mut egui::Ui) {
        Drivable::show(&mut self.shell, ui);
    }

    fn drive_context(&self) -> DriveContext {
        DriveContext {
            project: Some(self.project),
            ..Drivable::drive_context(&self.shell)
        }
    }
}

fn host_window(data: DataDir, project: ProjectId, ready: std_mpsc::Sender<()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("host runtime");
    runtime.block_on(async move {
        let mut client = Client::connect(&data, "ui-e2e-host")
            .await
            .expect("host connect");
        client.ui_host().await.expect("register as ui host");
        let ctx = egui::Context::default();
        let shell = Shell::new_sample(&ctx);
        let mut window =
            HeadlessWindow::new(ctx, Hosted { shell, project }, egui::vec2(1440.0, 900.0));
        let _ = ready.send(());
        while let Ok((_, call, request)) = client.next_ui_call().await {
            let answer = window.call(request);
            if client.ui_answer(call, answer).await.is_err() {
                break;
            }
        }
    });
}

struct Transcript {
    tool_names: Vec<String>,
    snapshot: String,
    click: String,
    after: String,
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
    let snapshot = mcp.tool("forge_ui_snapshot", json!({}))?;
    let click = mcp.tool("forge_ui_click", json!({"target": "title.layout.left"}))?;
    let after = mcp.tool("forge_ui_snapshot", json!({}))?;
    mcp.shutdown();
    Ok(Transcript {
        tool_names,
        snapshot,
        click,
        after,
    })
}

async fn wait_ready(data: &DataDir) {
    for _ in 0..200 {
        match Client::connect(data, "ui-e2e-ready").await {
            Ok(_) => return,
            Err(ClientError::NotRunning) => tokio::time::sleep(Duration::from_millis(25)).await,
            Err(err) => panic!("daemon readiness probe failed: {err}"),
        }
    }
    panic!("daemon never became ready");
}

struct Case {
    attach: McpAttach,
    data: DataDir,
    project: ProjectId,
    client: Client,
    turn: forge_core::agent::TurnId,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<Result<(), forge_daemon::DaemonError>>,
}

async fn start_case(ui_access: Option<&str>) -> Case {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let case = scratch_base().join(format!(
        "ui-e2e-{}-{}",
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
    config.ui_access_env = ui_access.map(str::to_owned);
    config.ui_forge_root = Some(root.clone());
    let (stop, stop_rx) = oneshot::channel();
    let serve_store: Arc<dyn Store> = store.clone();
    let task = tokio::spawn(serve(config, serve_store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;
    let client = Client::connect(&data, "ui-e2e-ui")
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
            prompt: "E2E_UI".to_owned(),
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
    let attach = driver
        .requests
        .lock()
        .expect("requests lock")
        .first()
        .and_then(|request| request.mcp.clone())
        .expect("the turn carries an MCP attach");
    Case {
        attach,
        data,
        project: project.id,
        client,
        turn,
        stop,
        task,
    }
}

impl Case {
    async fn finish(self) {
        self.client
            .interrupt_turn(self.turn)
            .await
            .expect("interrupt turn");
        drop(self.client);
        let _ = self.stop.send(());
        self.task
            .await
            .expect("daemon task panicked")
            .expect("daemon failed");
    }
}

#[cfg(feature = "dev-ui-drive")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scripted_agent_snapshots_and_clicks_a_headless_window_over_mcp() {
    let case = start_case(Some("drive")).await;
    let (ready_tx, ready_rx) = std_mpsc::channel();
    let (data, project) = (case.data.clone(), case.project);
    thread::spawn(move || host_window(data, project, ready_tx));
    tokio::task::spawn_blocking(move || ready_rx.recv_timeout(Duration::from_secs(10)))
        .await
        .expect("ready task")
        .expect("the headless window registered as a ui host");

    let attach = case.attach.clone();
    let transcript = tokio::task::spawn_blocking(move || scripted_agent(&attach))
        .await
        .expect("script task")
        .expect("scripted agent");

    for tool in ["forge_ui_snapshot", "forge_ui_click"] {
        assert!(
            transcript.tool_names.iter().any(|name| name == tool),
            "{:?}",
            transcript.tool_names
        );
    }
    assert!(
        transcript.snapshot.contains("sessions ("),
        "{}",
        transcript.snapshot
    );
    assert!(
        transcript.click.contains("hit the target"),
        "{}",
        transcript.click
    );
    assert!(
        transcript.click.contains("- sessions"),
        "{}",
        transcript.click
    );
    assert!(
        !transcript.after.contains("sessions ("),
        "{}",
        transcript.after
    );
    case.finish().await;
}

#[cfg(not(feature = "dev-ui-drive"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_normal_build_offers_no_forge_ui_tools() {
    let case = start_case(Some("drive")).await;
    let attach = case.attach.clone();
    let names = tokio::task::spawn_blocking(move || {
        let mut mcp = McpClient::start(&attach)?;
        mcp.initialize()?;
        let listed = mcp.rpc("tools/list", json!({}))?;
        mcp.shutdown();
        Ok::<_, String>(listed.to_string())
    })
    .await
    .expect("script task")
    .expect("tools/list");
    assert!(!names.contains("forge_ui_"), "{names}");
    case.finish().await;
}
