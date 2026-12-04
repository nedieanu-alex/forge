//! M7 acceptance: install, open, drive, take over, hand back and stop through a real daemon.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread;
use std::time::Duration;

use forge_browser::install::install_chrome_archive;
use forge_browser::pins::{CFT_VERSION, current_pin};
use forge_browser::service::{BrowserService, BrowserServiceConfig};
use forge_browser::{FakeCdp, NoSignIns};
use forge_core::agent::{AgentMode, StartTurn, TurnRow};
use forge_core::browser::{BrowserInput, Control, TabOwner};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::ipc::EngineInfo;
use forge_core::ipc_browser::{BrowserRequest, BrowserServiceReply};
use forge_core::{ProjectId, SessionId, Topic};
use forge_daemon::browser_wire::BrowserFactory;
use forge_daemon::client::{Client, ClientError};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_daemon::{DaemonConfig, DaemonError, serve};
use forge_engines::backend::{BoxFuture, McpAttach, TurnRequest};
use forge_install::{ArchiveKind, InstallOptions, InstallSource, PinnedArchive};
use forge_paths::fence::ProcessFence;
use forge_paths::install_map::InstalledBy;
use forge_paths::{DataDir, os};
use forge_store::{SqliteStore, Store};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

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

const STAGE_AFTER_CLICK: usize = 1;
const STAGE_BEFORE_BLOCKED_SNAPSHOT: usize = 2;
const STAGE_AFTER_BLOCKED_SNAPSHOT: usize = 3;
const RELEASE_BLOCKED_SNAPSHOT: usize = 1;
const RELEASE_STOPPED_CALL: usize = 2;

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

fn command_output(cmd: &mut Command, what: &str) -> std::process::Output {
    os::hide_child_console(cmd);
    cmd.output().unwrap_or_else(|err| panic!("{what}: {err}"))
}

fn git(repo: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args);
    let out = command_output(&mut cmd, "run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct ConditionalBrowserFactory {
    fake: Arc<FakeCdp>,
}

impl std::fmt::Debug for ConditionalBrowserFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConditionalBrowserFactory")
            .finish_non_exhaustive()
    }
}

impl BrowserFactory for ConditionalBrowserFactory {
    fn build(&self, config: BrowserServiceConfig) -> BrowserService {
        if config.chrome_binary.is_some() {
            BrowserService::with_cdp(config, self.fake.clone(), Arc::new(NoSignIns))
        } else {
            BrowserService::new(config, Arc::new(NoSignIns))
        }
    }
}

struct Harness {
    case: PathBuf,
    root: PathBuf,
    client: Client,
    store: Arc<SqliteStore>,
    driver: Arc<FakeDriver>,
    browser_fake: Arc<FakeCdp>,
    project: ProjectId,
    session: SessionId,
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<(), DaemonError>>,
}

impl Harness {
    async fn finish(self) {
        let Harness {
            client, stop, task, ..
        } = self;
        drop(client);
        let _ = stop.send(());
        task.await
            .expect("daemon task panicked")
            .expect("daemon failed");
    }
}

async fn wait_ready(data: &DataDir) {
    for _ in 0..200 {
        match Client::connect(data, "browser-e2e-ready").await {
            Ok(_) => return,
            Err(ClientError::NotRunning) => tokio::time::sleep(Duration::from_millis(25)).await,
            Err(err) => panic!("daemon readiness probe failed: {err}"),
        }
    }
    panic!("daemon never became ready");
}

async fn start_daemon(case: PathBuf, root: PathBuf, session: Option<SessionId>) -> Harness {
    let data = DataDir::from_flag(&case.join("data")).expect("data dir");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("open store"));
    let driver = Arc::new(FakeDriver::new());
    let browser_fake = Arc::new(FakeCdp::new());
    let mut config = DaemonConfig::new(data.clone());
    config.idle_exit = None;
    config.turn_driver = Some(driver.clone());
    config.browser_factory = Some(Arc::new(ConditionalBrowserFactory {
        fake: browser_fake.clone(),
    }));
    let (stop, stop_rx) = oneshot::channel();
    let serve_store: Arc<dyn Store> = store.clone();
    let task = tokio::spawn(serve(config, serve_store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;
    let client = Client::connect(&data, "browser-e2e-ui")
        .await
        .expect("connect UI client");
    let (project, _) = client.open_project(&root).await.expect("open test project");
    let session = match session {
        Some(session) => session,
        None => {
            client
                .create_session(project.id)
                .await
                .expect("create lead session")
                .session
                .id
        }
    };
    Harness {
        case,
        root,
        client,
        store,
        driver,
        browser_fake,
        project: project.id,
        session,
        stop,
        task,
    }
}

async fn new_harness(name: &str) -> Harness {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "browser-e2e-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );
    let case = scratch_base().join(unique);
    let root = case.join("repo");
    std::fs::create_dir_all(&root).expect("create project root");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    std::fs::write(root.join("base.txt"), "base\n").expect("write base file");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    start_daemon(case, root, None).await
}

fn start_build(session: SessionId, prompt: &str) -> StartTurn {
    StartTurn {
        session,
        prompt: prompt.to_owned(),
        mode: AgentMode::Build,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

async fn wait_turn_end(
    store: &SqliteStore,
    session: SessionId,
    turn: forge_core::agent::TurnId,
) -> TurnRow {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(row) = store
            .turns(session)
            .expect("read turns")
            .into_iter()
            .find(|row| row.id == turn && row.ended_ms.is_some())
        {
            return row;
        }
        assert!(std::time::Instant::now() < deadline, "turn did not end");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[derive(Debug, Default)]
struct ScriptControl {
    stage: AtomicUsize,
    release: AtomicUsize,
    logs: Mutex<Vec<String>>,
}

impl ScriptControl {
    fn set_stage(&self, stage: usize) {
        self.stage.store(stage, Ordering::SeqCst);
    }

    fn release(&self, release: usize) {
        self.release.store(release, Ordering::SeqCst);
    }

    fn wait_release(&self, release: usize) {
        while self.release.load(Ordering::SeqCst) < release {
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn logs(&self) -> Vec<String> {
        self.logs.lock().expect("script logs lock").clone()
    }
}

#[derive(Debug)]
struct FakeDriver {
    control: Arc<ScriptControl>,
    next_token: AtomicUsize,
}

impl FakeDriver {
    fn new() -> Self {
        FakeDriver {
            control: Arc::new(ScriptControl::default()),
            next_token: AtomicUsize::new(0),
        }
    }
}

struct NoInterrupt;

impl TurnInterrupt for NoInterrupt {
    fn interrupt(&self) {}
}

impl TurnDriver for FakeDriver {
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
            let n = self.next_token.fetch_add(1, Ordering::SeqCst) + 1;
            let (tx, rx) = mpsc::channel(16);
            let control = self.control.clone();
            tokio::spawn(run_fake_turn(engine, req, n, tx, control));
            Ok(DrivenTurn {
                events: rx,
                interrupt: Arc::new(NoInterrupt),
            })
        })
    }
}

async fn run_fake_turn(
    engine: EngineKind,
    req: TurnRequest,
    n: usize,
    tx: mpsc::Sender<EngineEvent>,
    control: Arc<ScriptControl>,
) {
    let _ = tx
        .send(EngineEvent::SessionStarted {
            engine,
            session_id: EngineSessionId::new(format!("engine-session-{n}")),
            resume: Some(ResumeToken::new(format!("resume-{n}"))),
            model: None,
        })
        .await;
    let text = match req.mcp.clone() {
        Some(attach) => {
            let prompt = req.prompt.clone();
            let script_control = control.clone();
            match tokio::task::spawn_blocking(move || {
                run_browser_script(&prompt, &attach, &script_control)
            })
            .await
            {
                Ok(Ok(lines)) => {
                    control
                        .logs
                        .lock()
                        .expect("script logs lock")
                        .extend(lines.iter().cloned());
                    lines.join("\n")
                }
                Ok(Err(err)) => {
                    control
                        .logs
                        .lock()
                        .expect("script logs lock")
                        .push(format!("ERROR {err}"));
                    format!("ERROR {err}")
                }
                Err(err) => format!("ERROR script task: {err}"),
            }
        }
        None => "turn had no MCP attachment".to_owned(),
    };
    let _ = tx.send(EngineEvent::TextFinal { text }).await;
    let _ = tx
        .send(EngineEvent::Usage {
            usage: TokenUsage::default(),
        })
        .await;
    let _ = tx
        .send(EngineEvent::Exited {
            outcome: TurnEnd::Completed { exit_code: Some(0) },
        })
        .await;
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
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "mcp stdin was not piped".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "mcp stdout was not piped".to_owned())?;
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
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "mcp stdin is closed".to_owned())?;
        let mut bytes = serde_json::to_vec(&value).map_err(|err| err.to_string())?;
        bytes.push(b'\n');
        stdin
            .write_all(&bytes)
            .and_then(|()| stdin.flush())
            .map_err(|err| format!("write mcp frame: {err}"))
    }

    fn read(&mut self) -> Result<Value, String> {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| "mcp response timed out".to_owned())?
            .map_err(|err| format!("read mcp frame: {err}"))?;
        serde_json::from_str(&line).map_err(|err| format!("mcp frame is not json: {err}: {line}"))
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;
        let response = self.read()?;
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
                "clientInfo": {"name": "forge-browser-e2e", "version": "0"}
            }),
        )?;
        self.write(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
    }

    fn shutdown(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            for _ in 0..80 {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => thread::sleep(Duration::from_millis(25)),
                    Err(_) => break,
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

fn browser_tool_text(mcp: &mut McpClient, name: &str, arguments: Value) -> Result<String, String> {
    let result = mcp.rpc(
        "tools/call",
        json!({
            "name": name,
            "arguments": arguments,
        }),
    )?;
    let text = result["content"][0]["text"]
        .as_str()
        .ok_or_else(|| format!("tool {name} returned no text: {result}"))?;
    if result["isError"].as_bool().unwrap_or(false) {
        return Err(text.to_owned());
    }
    Ok(text.to_owned())
}

fn run_browser_script(
    prompt: &str,
    attach: &McpAttach,
    control: &ScriptControl,
) -> Result<Vec<String>, String> {
    let mut mcp = McpClient::start(attach)?;
    mcp.initialize()?;
    let result = if prompt.contains("E2E_BROWSER_PREINSTALL") {
        preinstall_script(&mut mcp)
    } else if prompt.contains("E2E_BROWSER_ACCEPTANCE") {
        acceptance_script(&mut mcp, control)
    } else {
        Err("no browser e2e marker in prompt".to_owned())
    };
    mcp.shutdown();
    result
}

fn preinstall_script(mcp: &mut McpClient) -> Result<Vec<String>, String> {
    let err = browser_tool_text(
        mcp,
        "browser_navigate",
        json!({"url":"https://example.com/"}),
    )
    .expect_err("browser_navigate must fail before install");
    if !err.contains("Chrome for Testing is not installed")
        || !err.contains("forge browser install --dest <dir>")
    {
        return Err(format!("unguided not-installed error: {err}"));
    }
    Ok(vec!["preinstall guided error observed".to_owned()])
}

fn acceptance_script(mcp: &mut McpClient, control: &ScriptControl) -> Result<Vec<String>, String> {
    let navigate = browser_tool_text(
        mcp,
        "browser_navigate",
        json!({"url":"https://example.com/"}),
    )?;
    if !navigate.contains("Navigated to https://example.com/") {
        return Err(format!("unexpected navigate reply: {navigate}"));
    }
    let snapshot = browser_tool_text(mcp, "browser_snapshot", json!({}))?;
    if !snapshot.contains("button \"Save changes\" [ref=e1]") {
        return Err(format!("snapshot lacked the fixture button: {snapshot}"));
    }
    let click = browser_tool_text(mcp, "browser_click", json!({"target":"e1"}))?;
    if !click.contains("Clicked [e1]") {
        return Err(format!("unexpected click reply: {click}"));
    }
    control.set_stage(STAGE_AFTER_CLICK);
    control.wait_release(RELEASE_BLOCKED_SNAPSHOT);
    control.set_stage(STAGE_BEFORE_BLOCKED_SNAPSHOT);
    let blocked = browser_tool_text(mcp, "browser_snapshot", json!({}))?;
    if !blocked.contains("button \"Save changes\" [ref=e1]") {
        return Err(format!("post-handback snapshot failed: {blocked}"));
    }
    control.set_stage(STAGE_AFTER_BLOCKED_SNAPSHOT);
    control.wait_release(RELEASE_STOPPED_CALL);
    let stopped = browser_tool_text(mcp, "browser_snapshot", json!({}))
        .expect_err("browser_snapshot must fail after Stop");
    if !stopped.contains("stopped by the user") || !stopped.contains("do not retry") {
        return Err(format!("unexpected stopped error: {stopped}"));
    }
    Ok(vec!["acceptance browser script completed".to_owned()])
}

fn queue_acceptance_fixture(fake: &FakeCdp) {
    fake.respond_for(
        "Target.createBrowserContext",
        json!({"browserContextId":"ctx-agent-acceptance"}),
    );
    fake.respond_for(
        "Target.createTarget",
        json!({"targetId":"target-user-acceptance"}),
    );
    fake.respond_for(
        "Target.createTarget",
        json!({"targetId":"target-agent-acceptance"}),
    );
    fake.respond_for(
        "Target.attachToTarget",
        json!({"sessionId":"cdp-user-acceptance"}),
    );
    fake.respond_for(
        "Target.attachToTarget",
        json!({"sessionId":"cdp-agent-acceptance"}),
    );
    for _ in 0..2 {
        fake.respond_for(
            "Accessibility.getFullAXTree",
            json!({
                "nodes": [
                    {"nodeId":"1","role":{"value":"RootWebArea"},"name":{"value":"Fixture"},"childIds":["2"]},
                    {"nodeId":"2","backendDOMNodeId":22,"role":{"value":"button"},"name":{"value":"Save changes"},"childIds":[]}
                ]
            }),
        );
    }
    fake.respond_for(
        "DOM.getContentQuads",
        json!({"quads":[[10.0,20.0,110.0,20.0,110.0,60.0,10.0,60.0]]}),
    );
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn zip_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, body, mode) in entries {
        let offset = out.len() as u32;
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, body.len() as u32);
        push_u32(&mut out, body.len() as u32);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, body.len() as u32);
        push_u32(&mut central, body.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, mode << 16);
        push_u32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0);
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut out = String::new();
    for byte in digest.as_ref() {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

async fn byte_server(bytes: Arc<Vec<u8>>) -> String {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let bytes = bytes.clone();
            tokio::spawn(async move {
                let mut request = vec![0_u8; 8192];
                let _ = socket.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\ncontent-type: application/octet-stream\r\nconnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&bytes).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

async fn install_fake_chrome(data: &DataDir, dest: &Path) -> PathBuf {
    let pin = current_pin().expect("current platform pin");
    let binary_rel = pin.binary_rel.replace('\\', "/");
    let bytes = zip_bytes(&[(&binary_rel, b"fake chrome for testing", 0o100755)]);
    let archive = PinnedArchive {
        name: "chrome-for-testing".into(),
        version: CFT_VERSION.into(),
        file: pin.file.into(),
        size: bytes.len() as u64,
        sha256: Some(sha256_hex(&bytes)),
        unpacked_max: 1024 * 1024,
        kind: ArchiveKind::Zip,
        binary_rel: PathBuf::from(pin.binary_rel),
    };
    let base = byte_server(Arc::new(bytes)).await;
    let source = InstallSource::new(base).expect("loopback source");
    let outcome = install_chrome_archive(
        data,
        &source,
        &archive,
        InstallOptions {
            dest: dest.to_path_buf(),
            version: CFT_VERSION.into(),
            c_confirmed: false,
            installed_by: InstalledBy::User,
        },
    )
    .await
    .expect("install fake pinned archive");
    let forge_core::ipc_browser::BrowserAdminReply::Installed { binary, .. } = outcome else {
        panic!("install returned a non-install reply");
    };
    binary
}

async fn browser_request(client: &Client, request: BrowserRequest) -> BrowserServiceReply {
    let reply = client
        .browser(None, request)
        .await
        .expect("browser IPC request");
    reply.result.expect("browser service error")
}

async fn wait_stage(control: &ScriptControl, stage: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while control.stage.load(Ordering::SeqCst) < stage {
        assert!(
            std::time::Instant::now() < deadline,
            "script stage {stage} timed out; logs: {:?}",
            control.logs()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn assert_control(reply: BrowserServiceReply, wanted: Control) {
    let BrowserServiceReply::Control { control } = reply else {
        panic!("control request returned {reply:?}");
    };
    assert_eq!(control, wanted);
}

#[tokio::test]
async fn browser_e2e_install_open_drive_takeover_stop() {
    let first = new_harness("install-open-drive-takeover-stop").await;
    let case = first.case.clone();
    let root = first.root.clone();
    let project = first.project;
    let session = first.session;
    let status = browser_request(&first.client, BrowserRequest::Status).await;
    let BrowserServiceReply::Status {
        installed_version,
        binary,
    } = status
    else {
        panic!("status request returned {status:?}");
    };
    assert_eq!(installed_version, None);
    assert_eq!(binary, None);

    let preinstall_turn = first
        .client
        .start_turn(start_build(session, "E2E_BROWSER_PREINSTALL"))
        .await
        .expect("start preinstall turn");
    let turn = wait_turn_end(&first.store, session, preinstall_turn).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    assert!(
        first
            .driver
            .control
            .logs()
            .iter()
            .any(|line| line == "preinstall guided error observed"),
        "preinstall script failed: {:?}",
        first.driver.control.logs()
    );
    first.finish().await;

    let data = DataDir::from_flag(&case.join("data")).expect("data dir");
    let install_dest = case.join("chosen-tools");
    let installed_binary = install_fake_chrome(&data, &install_dest).await;
    assert!(installed_binary.is_file());
    assert!(install_dest.starts_with(scratch_base()));

    let second = start_daemon(case, root, Some(session)).await;
    queue_acceptance_fixture(&second.browser_fake);
    let status = browser_request(&second.client, BrowserRequest::Status).await;
    let BrowserServiceReply::Status {
        installed_version,
        binary,
    } = status
    else {
        panic!("status request returned {status:?}");
    };
    assert_eq!(installed_version.as_deref(), Some(CFT_VERSION));
    assert_eq!(binary, Some(installed_binary));

    let user_tab = browser_request(
        &second.client,
        BrowserRequest::OpenUserTab { project, url: None },
    )
    .await;
    let BrowserServiceReply::Tab { tab: user_tab } = user_tab else {
        panic!("open user tab returned {user_tab:?}");
    };

    let acceptance_turn = second
        .client
        .start_turn(start_build(session, "E2E_BROWSER_ACCEPTANCE"))
        .await
        .expect("start acceptance turn");
    wait_stage(&second.driver.control, STAGE_AFTER_CLICK).await;
    let view = second
        .client
        .browser_view(project)
        .await
        .expect("browser view");
    let agent_row = view
        .tabs
        .iter()
        .find(|row| matches!(row.owner, TabOwner::Agent { session: owner } if owner == session))
        .expect("agent tab missing")
        .clone();
    assert!(view.tabs.iter().any(|row| row.id == user_tab));

    let control = browser_request(
        &second.client,
        BrowserRequest::Control {
            tab: agent_row.id,
            cmd: forge_core::browser::ControlCmd::TakeOver,
        },
    )
    .await;
    assert_control(control, Control::User);
    second.driver.control.release(RELEASE_BLOCKED_SNAPSHOT);
    wait_stage(&second.driver.control, STAGE_BEFORE_BLOCKED_SNAPSHOT).await;

    browser_request(
        &second.client,
        BrowserRequest::Input {
            tab: agent_row.id,
            input: BrowserInput::Text {
                text: "user typed".into(),
            },
        },
    )
    .await;
    assert!(
        second
            .browser_fake
            .calls()
            .iter()
            .any(|call| call.method == "Input.insertText" && call.params["text"] == "user typed"),
        "user input never reached CDP"
    );

    let control = browser_request(
        &second.client,
        BrowserRequest::Control {
            tab: agent_row.id,
            cmd: forge_core::browser::ControlCmd::HandBack,
        },
    )
    .await;
    assert_control(control, Control::Agent);
    wait_stage(&second.driver.control, STAGE_AFTER_BLOCKED_SNAPSHOT).await;

    let control = browser_request(
        &second.client,
        BrowserRequest::Control {
            tab: agent_row.id,
            cmd: forge_core::browser::ControlCmd::Stop,
        },
    )
    .await;
    assert_control(control, Control::Stopped);
    second.driver.control.release(RELEASE_STOPPED_CALL);

    let turn = wait_turn_end(&second.store, session, acceptance_turn).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    assert!(
        second
            .driver
            .control
            .logs()
            .iter()
            .any(|line| line == "acceptance browser script completed"),
        "acceptance script failed: {:?}",
        second.driver.control.logs()
    );

    let events = second
        .store
        .events_after(None, Some(&Topic::project(project)), 500)
        .expect("read stored events");
    let steps = events
        .iter()
        .filter(|event| event.kind == "browser.step")
        .map(|event| &event.payload)
        .collect::<Vec<_>>();
    for tool in ["browser_navigate", "browser_snapshot", "browser_click"] {
        assert!(
            steps.iter().any(|payload| payload["step"]["tool"] == tool),
            "durable step {tool} missing: {steps:?}"
        );
    }
    assert!(
        steps.iter().any(|payload| {
            payload["step"]["tool"] == "browser_snapshot" && payload["step"]["outcome"] == "failed"
        }),
        "stopped agent call was not recorded as a durable failed step: {steps:?}"
    );
    assert!(
        events.iter().any(|event| event.kind == "browser.control"),
        "durable control events missing"
    );
    assert!(
        events.iter().any(|event| event.kind == "browser.tab"),
        "durable tab events missing"
    );
    second.finish().await;
}
