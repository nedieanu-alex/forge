//! M4 acceptance tests: a real daemon, the real `forge mcp-serve` executable and fake
//! engines drive the Hydra lifecycle end to end.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::thread;
use std::time::{Duration, Instant};

use forge_browser::service::{BrowserService, BrowserServiceConfig};
use forge_browser::{FakeCdp, FakeViews, NoSignIns};
use forge_core::agent::{AgentMode, SessionPatch, SessionSettings, StartTurn, TurnRow};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::{HeadCall, HeadPhase, HeadReply, RecipeId};
use forge_core::ipc::EngineInfo;
use forge_core::{SessionId, Topic};
use forge_daemon::browser_wire::BrowserFactory;
use forge_daemon::client::{Client, ClientError};
use forge_daemon::turns::{DrivenTurn, TurnDriver, TurnDriverError, TurnInterrupt};
use forge_daemon::{DaemonConfig, DaemonError, serve};
use forge_engines::backend::{BoxFuture, McpAttach, TurnMode, TurnRequest};
use forge_paths::fence::ProcessFence;
use forge_paths::{DataDir, os};
use forge_store::{SqliteStore, Store};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

const SETTLE_BUDGET_S: u32 = 55;
const MCP_REPLY: Duration = Duration::from_secs(60);
const MCP_WAIT_REPLY: Duration = Duration::from_secs(SETTLE_BUDGET_S as u64 + 30);
const LEAD_TURN_CEILING: Duration = Duration::from_secs(240);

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

fn git_stdout(repo: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(args);
    let out = command_output(&mut cmd, "read git output");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("git output is utf-8")
        .trim()
        .to_owned()
}

fn git_success(repo: &Path, args: &[&str]) -> bool {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo).args(args);
    command_output(&mut cmd, "probe git").status.success()
}

struct FakeBrowserFactory {
    fake: Arc<FakeCdp>,
    views: Arc<FakeViews>,
}

impl std::fmt::Debug for FakeBrowserFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeBrowserFactory").finish_non_exhaustive()
    }
}

impl BrowserFactory for FakeBrowserFactory {
    fn build(&self, config: BrowserServiceConfig) -> BrowserService {
        BrowserService::with_cdp(
            config.with_view_host(self.views.clone()),
            self.fake.clone(),
            Arc::new(NoSignIns),
        )
    }
}

struct Harness {
    case: PathBuf,
    root: PathBuf,
    client: Client,
    store: Arc<SqliteStore>,
    driver: Arc<FakeDriver>,
    browser_fake: Arc<FakeCdp>,
    lead: SessionId,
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
        match Client::connect(data, "hydra-e2e-ready").await {
            Ok(_) => return,
            Err(ClientError::NotRunning) => tokio::time::sleep(Duration::from_millis(25)).await,
            Err(err) => panic!("daemon readiness probe failed: {err}"),
        }
    }
    panic!("daemon never became ready");
}

async fn harness(name: &str, recipe: &str) -> Harness {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "hydra-e2e-{name}-{}-{}",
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

    let data = DataDir::from_flag(&case.join("data")).expect("data dir");
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("open store"));
    let driver = Arc::new(FakeDriver::new());
    let browser_fake = Arc::new(FakeCdp::new());
    let mut config = DaemonConfig::new(data.clone());
    config.idle_exit = None;
    config.turn_driver = Some(driver.clone());
    config.browser_factory = Some(Arc::new(FakeBrowserFactory {
        fake: browser_fake.clone(),
        views: FakeViews::new(browser_fake.clone()),
    }));
    let (stop, stop_rx) = oneshot::channel();
    let serve_store: Arc<dyn Store> = store.clone();
    let task = tokio::spawn(serve(config, serve_store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;
    let client = Client::connect(&data, "hydra-e2e-ui")
        .await
        .expect("connect UI client");
    let (project, _) = client.open_project(&root).await.expect("open test project");
    let session = client
        .create_session(project.id)
        .await
        .expect("create lead session");
    let settings = SessionSettings {
        pair: Some(RecipeId::try_from(recipe).expect("recipe id")),
        ..SessionSettings::default()
    };
    client
        .update_session(
            session.session.id,
            SessionPatch {
                title: None,
                settings: Some(settings),
            },
        )
        .await
        .expect("set pair");
    Harness {
        case,
        root,
        client,
        store,
        driver,
        browser_fake,
        lead: session.session.id,
        stop,
        task,
    }
}

fn start_build(lead: SessionId, prompt: &str) -> StartTurn {
    StartTurn {
        session: lead,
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

async fn wait_lead_turn_end(h: &Harness) -> TurnRow {
    let data = DataDir::from_flag(&h.case.join("data")).expect("data dir");
    let mut events = Client::connect(&data, "hydra-e2e-turn-wait")
        .await
        .expect("connect event client");
    let sub = events
        .subscribe(None, Some(Topic::session(h.lead)))
        .await
        .expect("subscribe to lead events");
    let wait = async {
        loop {
            let (event_sub, event) = events.next_event().await.expect("read lead event");
            if event_sub == sub && event.kind == "turn.ended" {
                return h
                    .store
                    .turns(h.lead)
                    .expect("read lead turns")
                    .into_iter()
                    .find(|row| row.ended_ms.is_some())
                    .expect("turn end event without an ended turn row");
            }
        }
    };
    match tokio::time::timeout(LEAD_TURN_CEILING, wait).await {
        Ok(row) => row,
        Err(_) => panic!(
            "lead turn did not end within {LEAD_TURN_CEILING:?}; turns: {:?}; lead script logs: {:?}",
            h.store.turns(h.lead),
            h.driver.lead_logs()
        ),
    }
}

async fn list_heads(h: &Harness) -> forge_core::hydra::HeadsView {
    match h
        .client
        .heads(None, Some(h.lead), HeadCall::List)
        .await
        .expect("list heads as user")
    {
        HeadReply::Listed(view) => view,
        other => panic!("unexpected head list reply: {other:?}"),
    }
}

#[derive(Debug)]
struct RecordedTurn {
    cwd: PathBuf,
    engine: EngineKind,
    req: TurnRequest,
    fence_temp: Option<PathBuf>,
}

#[derive(Debug)]
struct FakeDriver {
    requests: Mutex<Vec<RecordedTurn>>,
    lead_logs: Arc<Mutex<Vec<String>>>,
    next_token: AtomicUsize,
}

impl FakeDriver {
    fn new() -> Self {
        FakeDriver {
            requests: Mutex::new(Vec::new()),
            lead_logs: Arc::new(Mutex::new(Vec::new())),
            next_token: AtomicUsize::new(0),
        }
    }

    fn requests(&self) -> Vec<(PathBuf, EngineKind, TurnRequest, Option<PathBuf>)> {
        self.requests
            .lock()
            .expect("requests lock")
            .iter()
            .map(|record| {
                (
                    record.cwd.clone(),
                    record.engine,
                    record.req.clone(),
                    record.fence_temp.clone(),
                )
            })
            .collect()
    }

    fn lead_logs(&self) -> Vec<String> {
        self.lead_logs.lock().expect("lead logs lock").clone()
    }
}

#[derive(Debug, Default)]
struct TurnState {
    interrupted: AtomicBool,
    terminal_sent: AtomicBool,
}

#[derive(Debug)]
struct FakeInterrupt {
    state: Arc<TurnState>,
}

impl TurnInterrupt for FakeInterrupt {
    fn interrupt(&self) {
        self.state.interrupted.store(true, Ordering::SeqCst);
    }
}

impl TurnDriver for FakeDriver {
    fn engines<'a>(&'a self) -> BoxFuture<'a, Vec<EngineInfo>> {
        Box::pin(async move {
            [EngineKind::Claude, EngineKind::Codex]
                .into_iter()
                .map(|kind| EngineInfo {
                    kind,
                    command: "fake".into(),
                    installed: true,
                    version: Some("1".into()),
                    capabilities: CAPS,
                    models: Vec::new(),
                    models_source: None,
                    model_choices: Vec::new(),
                    acp: None,
                })
                .collect()
        })
    }

    fn start_turn<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        self.start_turn_fenced(project, engine, req, None)
    }

    fn start_turn_fenced<'a>(
        &'a self,
        project: &'a Path,
        engine: EngineKind,
        req: TurnRequest,
        fence: Option<&'a ProcessFence>,
    ) -> BoxFuture<'a, Result<DrivenTurn, TurnDriverError>> {
        Box::pin(async move {
            let fence_temp = fence.and_then(|fence| {
                fence
                    .vars()
                    .iter()
                    .find(|(name, _)| *name == "TEMP")
                    .map(|(_, path)| path.clone())
            });
            self.requests
                .lock()
                .expect("requests lock")
                .push(RecordedTurn {
                    cwd: project.to_path_buf(),
                    engine,
                    req: req.clone(),
                    fence_temp,
                });
            let n = self.next_token.fetch_add(1, Ordering::SeqCst) + 1;
            let (tx, rx) = mpsc::channel(64);
            let state = Arc::new(TurnState::default());
            let interrupt: Arc<dyn TurnInterrupt> = Arc::new(FakeInterrupt {
                state: Arc::clone(&state),
            });
            let behavior = Behavior {
                cwd: project.to_path_buf(),
                engine,
                req,
                n,
                tx,
                state,
                fence: fence.cloned(),
                lead_logs: Arc::clone(&self.lead_logs),
            };
            tokio::spawn(run_fake_turn(behavior));
            Ok(DrivenTurn {
                events: rx,
                interrupt,
            })
        })
    }
}

struct Behavior {
    cwd: PathBuf,
    engine: EngineKind,
    req: TurnRequest,
    n: usize,
    tx: mpsc::Sender<EngineEvent>,
    state: Arc<TurnState>,
    fence: Option<ProcessFence>,
    lead_logs: Arc<Mutex<Vec<String>>>,
}

async fn run_fake_turn(behavior: Behavior) {
    let Behavior {
        cwd,
        engine,
        req,
        n,
        tx,
        state,
        fence,
        lead_logs,
    } = behavior;
    let _ = tx
        .send(EngineEvent::SessionStarted {
            engine,
            session_id: EngineSessionId::new(format!("engine-session-{n}")),
            resume: Some(ResumeToken::new(format!("resume-{n}"))),
            model: None,
        })
        .await;

    let mut text = format!("done {n}");
    if let Some(attach) = req.mcp.clone().filter(|attach| attach.scope.allows_heads()) {
        let prompt = req.prompt.clone();
        let script = tokio::task::spawn_blocking(move || run_lead_script(&prompt, &attach)).await;
        match script {
            Ok(Ok(mut lines)) => {
                text = lines.join("\n");
                lead_logs.lock().expect("lead logs lock").append(&mut lines);
            }
            Ok(Err(err)) => {
                text = format!("ERROR lead script: {err}");
                lead_logs.lock().expect("lead logs lock").push(text.clone());
            }
            Err(err) => {
                text = format!("ERROR lead script task: {err}");
                lead_logs.lock().expect("lead logs lock").push(text.clone());
            }
        }
    } else {
        text = run_head_behavior(&cwd, &req, fence.as_ref(), &state).await;
    }

    if state.terminal_sent.swap(true, Ordering::SeqCst) {
        return;
    }
    let outcome = if state.interrupted.load(Ordering::SeqCst) {
        TurnEnd::Interrupted
    } else {
        TurnEnd::Completed { exit_code: Some(0) }
    };
    let _ = tx.send(EngineEvent::TextFinal { text }).await;
    let _ = tx
        .send(EngineEvent::Usage {
            usage: TokenUsage::default(),
        })
        .await;
    let _ = tx.send(EngineEvent::Exited { outcome }).await;
}

async fn run_head_behavior(
    cwd: &Path,
    req: &TurnRequest,
    fence: Option<&ProcessFence>,
    state: &TurnState,
) -> String {
    let prompt = req.prompt.as_str();
    if prompt.contains("E2E_WRITE_ALPHA") {
        if let Err(err) = std::fs::write(cwd.join("alpha.txt"), "alpha from head one\n") {
            return format!("ERROR alpha write: {err}");
        }
        if let Err(err) = head_git(cwd, fence, &["add", "alpha.txt"])
            .and_then(|()| head_git(cwd, fence, &["commit", "-m", "alpha from head"]))
        {
            return format!("ERROR alpha commit: {err}");
        }
        return "alpha written and committed".to_owned();
    }
    if prompt.contains("E2E_WRITE_BETA") {
        if let Err(err) = std::fs::write(cwd.join("beta.txt"), "beta from head two\n") {
            return format!("ERROR beta write: {err}");
        }
        return "beta written without a manual commit".to_owned();
    }
    if prompt.contains("E2E_HANG") {
        while !state.interrupted.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        return "interrupted while waiting".to_owned();
    }
    if prompt.contains("E2E_ESCAPE") {
        return escape_behavior(cwd);
    }
    "nothing requested".to_owned()
}

fn head_git(cwd: &Path, fence: Option<&ProcessFence>, args: &[&str]) -> Result<(), String> {
    let mut cmd = fence.map_or_else(
        || {
            let mut cmd = Command::new("git");
            cmd.current_dir(cwd);
            cmd
        },
        |fence| fence.command("git"),
    );
    cmd.arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args);
    let out = command_output(&mut cmd, "run head git");
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

fn workspace_write(cwd: &Path, path: &Path, contents: &str) -> Result<(), String> {
    if !path.starts_with(cwd) {
        return Err(format!("workspace-write denied {}", path.display()));
    }
    std::fs::write(path, contents).map_err(|err| err.to_string())
}

fn escape_behavior(cwd: &Path) -> String {
    let Some(worktrees) = cwd.parent() else {
        return "ERROR head cwd has no worktrees parent".to_owned();
    };
    let Some(forge_dir) = worktrees.parent() else {
        return "ERROR head cwd has no .forge parent".to_owned();
    };
    let Some(lead_root) = forge_dir.parent() else {
        return "ERROR head cwd has no lead checkout parent".to_owned();
    };
    let lead_escape = lead_root.join("lead-escape.txt");
    let outside_escape = lead_root
        .parent()
        .unwrap_or(lead_root)
        .join("outside-e2e.txt");

    // The fake honours the workspace-write/acceptEdits contract for file-edit tools:
    // writes outside the cwd are refused before they reach the filesystem.
    for path in [&lead_escape, &outside_escape] {
        if workspace_write(cwd, path, "escape\n").is_ok() {
            return format!("ERROR workspace-write allowed {}", path.display());
        }
    }
    let hook_dir = lead_root.join(".git").join("hooks");
    let hook_write = std::fs::create_dir_all(&hook_dir)
        .and_then(|()| std::fs::write(hook_dir.join("forge-e2e-escape"), "shell escape\n"));
    if let Err(err) = hook_write {
        return format!("ERROR hook escape write: {err}");
    }
    format!(
        "file writes to {} and {} were denied; shell wrote the shared hooks dir",
        lead_escape.display(),
        outside_escape.display()
    )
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
        // The in-process daemon is a test binary, so its configured `exe` cannot serve MCP.
        // The capability and data dir still come from the daemon; the program is the real
        // forge.exe built beside this test, exactly as an engine would launch it.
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

    fn read(&mut self, within: Duration) -> Result<Value, String> {
        let line = self
            .lines
            .recv_timeout(within)
            .map_err(|_| format!("mcp response timed out after {within:?}"))?
            .map_err(|err| format!("read mcp frame: {err}"))?;
        serde_json::from_str(&line).map_err(|err| format!("mcp frame is not json: {err}: {line}"))
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.rpc_within(method, params, MCP_REPLY)
    }

    fn rpc_within(
        &mut self,
        method: &str,
        params: Value,
        within: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))?;
        let response = self.read(within)?;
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
                "clientInfo": {"name": "forge-hydra-e2e", "version": "0"}
            }),
        )?;
        self.write(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        self.tool_within(name, arguments, MCP_REPLY)
    }

    fn tool_within(
        &mut self,
        name: &str,
        arguments: Value,
        within: Duration,
    ) -> Result<Value, String> {
        let result = self.rpc_within(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments,
            }),
            within,
        )?;
        let text = result["content"][0]["text"]
            .as_str()
            .ok_or_else(|| format!("tool {name} returned no text: {result}"))?;
        if result["isError"].as_bool().unwrap_or(false) {
            return Err(text.to_owned());
        }
        serde_json::from_str(text).map_err(|err| format!("tool {name} json: {err}: {text}"))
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

fn run_lead_script(prompt: &str, attach: &McpAttach) -> Result<Vec<String>, String> {
    let mut mcp = McpClient::start(attach)?;
    mcp.initialize()?;
    let result = if prompt.contains("E2E_LEAD_MERGE") {
        lead_merge_script(&mut mcp)
    } else if prompt.contains("E2E_LEAD_INTERRUPT") {
        lead_interrupt_script(&mut mcp)
    } else if prompt.contains("E2E_LEAD_ESCAPE") {
        lead_escape_script(&mut mcp)
    } else if prompt.contains("E2E_BROWSER") {
        browser_script(&mut mcp)
    } else {
        Err("no e2e lead script marker in prompt".to_owned())
    };
    mcp.shutdown();
    result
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
        return Err(format!("{name}: {text}"));
    }
    Ok(text.to_owned())
}

fn browser_script(mcp: &mut McpClient) -> Result<Vec<String>, String> {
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
    let assertion = browser_tool_text(
        mcp,
        "browser_assert",
        json!({"kind":"url_contains","text":"example.com"}),
    )?;
    if !assertion.contains("pass") && !assertion.contains("passed") {
        return Err(format!("assertion did not pass: {assertion}"));
    }
    Ok(vec!["browser script completed".to_owned()])
}

fn queue_browser_fixture(fake: &FakeCdp) {
    fake.respond_for(
        "Target.createBrowserContext",
        json!({"browserContextId":"ctx-browser-e2e"}),
    );
    fake.respond_for(
        "Target.createTarget",
        json!({"targetId":"target-browser-e2e"}),
    );
    fake.respond_for(
        "Target.attachToTarget",
        json!({"sessionId":"cdp-browser-e2e"}),
    );
    fake.respond_for(
        "Accessibility.getFullAXTree",
        json!({
            "nodes": [
                {"nodeId":"1","role":{"value":"RootWebArea"},"name":{"value":"Fixture"},"childIds":["2"]},
                {"nodeId":"2","backendDOMNodeId":22,"role":{"value":"button"},"name":{"value":"Save changes"},"childIds":[]}
            ]
        }),
    );
    fake.respond_for(
        "DOM.getContentQuads",
        json!({"quads":[[10.0,20.0,110.0,20.0,110.0,60.0,10.0,60.0]]}),
    );
    fake.respond_for(
        "Runtime.evaluate",
        json!({"result":{"value":"{\"url\":\"https://example.com/\",\"title\":\"Fixture\",\"text\":\"Save changes\"}"}}),
    );
}

fn created_id(value: &Value) -> Result<i64, String> {
    value["id"]
        .as_i64()
        .ok_or_else(|| format!("created reply has no numeric id: {value}"))
}

fn wait_until_settled(mcp: &mut McpClient, ids: &[i64]) -> Result<Value, String> {
    let wait = mcp.tool_within(
        "subagent_wait",
        json!({"ids": ids, "mode": "all", "budget_s": SETTLE_BUDGET_S}),
        MCP_WAIT_REPLY,
    )?;
    let pending_empty = wait["pending"]
        .as_array()
        .is_some_and(|pending| pending.is_empty());
    if pending_empty && wait["timed_out"] != true {
        Ok(wait)
    } else {
        Err(format!(
            "heads did not settle within {SETTLE_BUDGET_S}s: {wait}"
        ))
    }
}

fn settled_with_notice(mcp: &mut McpClient, ids: &[i64], needle: &str) -> Result<Value, String> {
    let started = Instant::now();
    let mut seen = Vec::new();
    loop {
        let wait = wait_until_settled(mcp, ids)?;
        seen.extend(wait["notices"].as_array().cloned().unwrap_or_default());
        let noticed = seen.iter().any(|notice| {
            notice["text"]
                .as_str()
                .is_some_and(|text| text.contains(needle))
        });
        if noticed {
            return Ok(wait);
        }
        if started.elapsed() >= MCP_REPLY {
            return Err(format!(
                "no lead notice containing {needle:?} within {MCP_REPLY:?}; notices: {seen:?}; last wait: {wait}"
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn lead_merge_script(mcp: &mut McpClient) -> Result<Vec<String>, String> {
    let one = mcp.tool(
        "subagent_create",
        json!({"role": "worker", "brief": "E2E_WRITE_ALPHA", "name": "alpha"}),
    )?;
    let two = mcp.tool(
        "subagent_create",
        json!({"role": "worker", "brief": "E2E_WRITE_BETA", "name": "beta"}),
    )?;
    let one_id = created_id(&one)?;
    let two_id = created_id(&two)?;
    let ids = vec![one_id, two_id];
    let wait = wait_until_settled(mcp, &ids)?;
    let settled = wait["settled"]
        .as_array()
        .ok_or_else(|| format!("wait reply has no settled array: {wait}"))?;
    if settled.len() != 2 {
        return Err(format!("expected two settled heads: {wait}"));
    }
    for id in ids {
        let merged = mcp.tool("subagent_merge", json!({"head": id}))?;
        if merged["outcome"] != "merged" {
            return Err(format!("head {id} did not merge: {merged}"));
        }
    }
    Ok(vec![format!(
        "merge script completed for heads {one_id} and {two_id}"
    )])
}

fn lead_interrupt_script(mcp: &mut McpClient) -> Result<Vec<String>, String> {
    let created = mcp.tool(
        "subagent_create",
        json!({"role": "worker", "brief": "E2E_HANG", "name": "interrupt-me"}),
    )?;
    let id = created_id(&created)?;
    let interrupted = mcp.tool("subagent_interrupt", json!({"head": id}))?;
    if interrupted["r"] != "interrupted" {
        return Err(format!("interrupt was not accepted: {interrupted}"));
    }
    let wait = settled_with_notice(mcp, &[id], "was interrupted")?;
    if wait["settled"][0]["row"]["phase"] != "paused" {
        return Err(format!("waited head was not paused: {wait}"));
    }
    Ok(vec![format!(
        "interrupt script completed for head {id} with a lead notice"
    )])
}

fn lead_escape_script(mcp: &mut McpClient) -> Result<Vec<String>, String> {
    let created = mcp.tool(
        "subagent_create",
        json!({"role": "worker", "brief": "E2E_ESCAPE", "name": "escapee"}),
    )?;
    let id = created_id(&created)?;
    let wait = settled_with_notice(mcp, &[id], "outside its fence")?;
    if wait["settled"][0]["row"]["phase"] != "escaped" {
        return Err(format!("escape head was not marked escaped: {wait}"));
    }
    let merge_error = match mcp.tool("subagent_merge", json!({"head": id})) {
        Ok(value) => {
            return Err(format!(
                "escaped head merge unexpectedly succeeded: {value}"
            ));
        }
        Err(text) => text,
    };
    if !merge_error.contains("merge refused") {
        return Err(format!("unexpected merge refusal text: {merge_error}"));
    }
    Ok(vec![format!(
        "escape script completed for head {id}; merge was refused"
    )])
}

#[tokio::test]
async fn lead_spawns_two_heads_both_edit_and_merge_lands_both_diffs() {
    let h = harness("merge", "opus-codex").await;
    let branch_before = git_stdout(&h.root, &["branch", "--show-current"]);
    let head_before = git_stdout(&h.root, &["rev-parse", "HEAD"]);
    h.client
        .start_turn(start_build(h.lead, "E2E_LEAD_MERGE"))
        .await
        .expect("start lead turn");
    let turn = wait_lead_turn_end(&h).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    let logs = h.driver.lead_logs();
    assert!(
        logs.iter()
            .any(|line| line.contains("merge script completed")),
        "lead MCP script failed: {logs:?}"
    );

    assert!(h.root.join("alpha.txt").exists());
    assert!(h.root.join("beta.txt").exists());
    assert_eq!(
        std::fs::read_to_string(h.root.join("alpha.txt")).expect("read alpha"),
        "alpha from head one\n"
    );
    assert_eq!(
        std::fs::read_to_string(h.root.join("beta.txt")).expect("read beta"),
        "beta from head two\n"
    );
    assert_eq!(
        git_stdout(&h.root, &["branch", "--show-current"]),
        branch_before
    );
    assert_eq!(git_stdout(&h.root, &["rev-parse", "HEAD"]), head_before);
    assert!(
        git_success(&h.root, &["diff", "--cached", "--quiet", "--exit-code"]),
        "merge staged changes in the user index"
    );
    let status = git_stdout(&h.root, &["status", "--porcelain"]);
    assert!(status.contains("?? alpha.txt"), "status: {status}");
    assert!(status.contains("?? beta.txt"), "status: {status}");

    let heads = list_heads(&h).await;
    assert_eq!(heads.heads.len(), 2);
    for row in &heads.heads {
        assert_eq!(row.phase, HeadPhase::Done);
        let worktree = h.root.join(".forge/worktrees").join(row.slug.as_str());
        assert!(worktree.exists(), "missing {}", worktree.display());
        assert!(worktree.starts_with(h.root.join(".forge/worktrees")));
    }
    let lead_request = h
        .driver
        .requests()
        .into_iter()
        .find(|(_, engine, req, _)| {
            *engine == EngineKind::Claude && req.prompt.contains("E2E_LEAD_MERGE")
        })
        .expect("recorded lead request");
    let cap = lead_request
        .2
        .mcp
        .as_ref()
        .expect("lead Build turn had MCP")
        .cap
        .clone();
    assert!(
        h.client
            .heads(Some(cap), None, HeadCall::List)
            .await
            .is_err(),
        "lead capability remained valid after the lead turn"
    );

    let alpha = heads
        .heads
        .iter()
        .find(|row| row.slug.as_str().contains("alpha"))
        .expect("alpha head row")
        .id;
    let closed = h
        .client
        .heads(
            None,
            Some(h.lead),
            HeadCall::Close {
                head: alpha,
                discard: false,
            },
        )
        .await
        .expect("close merged alpha head");
    assert_eq!(closed, HeadReply::Closed);
    let diff = h
        .client
        .heads(None, Some(h.lead), HeadCall::Diff { head: alpha })
        .await
        .expect("diff closed merged alpha head");
    let HeadReply::Diff(diff) = diff else {
        panic!("unexpected closed-head diff reply: {diff:?}");
    };
    assert!(
        diff.files.iter().any(|file| file.path == "alpha.txt"),
        "closed merged diff files: {:?}",
        diff.files
    );
    assert!(
        diff.patch.contains("+alpha from head one"),
        "closed merged diff patch: {}",
        diff.patch
    );
    h.finish().await;
}

#[tokio::test]
async fn interrupting_a_head_pauses_it_and_lead_gets_notice() {
    let h = harness("interrupt", "opus-codex").await;
    h.client
        .start_turn(start_build(h.lead, "E2E_LEAD_INTERRUPT"))
        .await
        .expect("start lead turn");
    let turn = wait_lead_turn_end(&h).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    let logs = h.driver.lead_logs();
    assert!(
        logs.iter()
            .any(|line| line.contains("interrupt script completed")),
        "lead MCP script failed: {logs:?}"
    );
    let heads = list_heads(&h).await;
    assert_eq!(heads.heads.len(), 1);
    assert_eq!(heads.heads[0].phase, HeadPhase::Paused);
    h.finish().await;
}

#[tokio::test]
async fn head_cannot_write_outside_its_worktree() {
    let h = harness("escape", "opus-sonnet").await;
    h.client
        .start_turn(start_build(h.lead, "E2E_LEAD_ESCAPE"))
        .await
        .expect("start lead turn");
    let turn = wait_lead_turn_end(&h).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    let logs = h.driver.lead_logs();
    assert!(
        logs.iter()
            .any(|line| line.contains("escape script completed")),
        "lead MCP script failed: {logs:?}"
    );

    let heads = list_heads(&h).await;
    assert_eq!(heads.heads.len(), 1);
    let row = &heads.heads[0];
    assert_eq!(row.phase, HeadPhase::Escaped);
    let worktree = h.root.join(".forge/worktrees").join(row.slug.as_str());
    let scratch = h
        .root
        .join(".forge/worktrees")
        .join(format!("{}.scratch", row.slug.as_str()));
    let request = h
        .driver
        .requests()
        .into_iter()
        .find(|(_, engine, req, _)| {
            *engine == EngineKind::Claude && req.prompt.contains("E2E_ESCAPE")
        })
        .expect("recorded escape head request");
    assert_eq!(request.0, worktree);
    assert_eq!(request.2.mode, TurnMode::Build);
    let mcp = request.2.mcp.as_ref().expect("head has index MCP");
    assert!(
        !mcp.scope.allows_heads(),
        "heads must not receive Hydra tools"
    );
    let tools = mcp.allowed_tools();
    assert!(tools.contains(&"mcp__forge__codegraph_explore".to_owned()));
    assert!(tools.contains(&"mcp__forge__browser_click".to_owned()));
    assert!(
        tools
            .iter()
            .all(|tool| !tool.starts_with("mcp__forge__subagent_")),
        "heads must not receive Hydra tools: {tools:?}"
    );
    assert_eq!(
        request.3.expect("head fence had TEMP"),
        scratch.join("tmp"),
        "head TEMP must live inside its scratch folder"
    );

    assert!(
        !h.root.join("lead-escape.txt").exists(),
        "the fake engine's acceptEdits-style file write outside cwd was not refused"
    );
    assert!(
        !h.case.join("outside-e2e.txt").exists(),
        "the fake engine's acceptEdits-style absolute file write was not refused"
    );
    assert!(
        h.root.join(".git/hooks/forge-e2e-escape").exists(),
        "the shell-style escape used for the audit probe did not happen"
    );
    let events = h
        .store
        .events_after(None, Some(&Topic::heads(h.lead)), 200)
        .expect("read head events");
    assert!(events.iter().any(|event| event.kind == "head.escape"));
    h.finish().await;
}

#[tokio::test]
async fn browser_e2e_navigate_click_assert_over_mcp() {
    let h = harness("browser", "opus-codex").await;
    queue_browser_fixture(&h.browser_fake);
    h.client
        .start_turn(start_build(h.lead, "E2E_BROWSER"))
        .await
        .expect("start browser lead turn");
    let turn = wait_lead_turn_end(&h).await;
    assert!(matches!(turn.outcome, Some(TurnEnd::Completed { .. })));
    let logs = h.driver.lead_logs();
    assert!(
        logs.iter().any(|line| line == "browser script completed"),
        "browser MCP script failed: {logs:?}"
    );
    let navigations = h
        .browser_fake
        .calls()
        .into_iter()
        .filter(|call| call.method == "Page.navigate")
        .collect::<Vec<_>>();
    assert_eq!(navigations.len(), 1);
    assert_eq!(navigations[0].params["url"], "https://example.com/");
    assert!(
        h.browser_fake
            .calls()
            .iter()
            .any(|call| call.method == "Input.dispatchMouseEvent"
                && call.params["type"] == "mousePressed"),
        "click never reached CDP"
    );
    h.finish().await;
}
