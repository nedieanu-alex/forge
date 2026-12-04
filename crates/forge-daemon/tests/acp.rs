#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{config, data_dir, scratch_base, start};
use forge_core::Topic;
use forge_core::acp::{
    AcpSelection, AgentId, AgentOrigin, AgentState, ConfigOption, ConfigValue, UserAgent,
};
use forge_core::agent::{AgentMode, EffortLevel, ModelId, StartTurn};
use forge_core::engine::{EngineKind, TurnEnd};
use forge_core::ipc::{EngineInfo, IpcErrorCode, ModelSource};
use forge_daemon::CliTurnDriver;
use forge_daemon::acp_agents::{AgentLookup, OptionsCache, refresh_registry_if_due};
use forge_daemon::client::{Client, ClientError};
use forge_paths::DataDir;
use forge_store::{SqliteStore, Store};
use serde_json::json;

fn fake_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_forge-daemon-fake-acp"))
}

fn lookup_path() -> (OsString, OsString) {
    let dir = fake_exe().parent().unwrap().as_os_str().to_owned();
    let pathext = if cfg!(windows) { ".EXE" } else { "" };
    (dir, OsString::from(pathext))
}

fn agent(id: &str) -> AgentId {
    AgentId::try_from(id).unwrap()
}

fn registry(scenario: &str, log: &Path) -> Vec<u8> {
    let platform = forge_engines::acp::agents::platform_key().unwrap();
    let mut binary = serde_json::Map::new();
    binary.insert(
        platform.to_owned(),
        json!({
            "archive": "https://example.invalid/fake.zip",
            "cmd": "./forge-daemon-fake-acp.exe",
            "args": [scenario, "--log", log.to_string_lossy()],
        }),
    );
    serde_json::to_vec(&json!({
        "version": "1.0.0",
        "agents": [
            {"id": "fake-acp", "name": "Fake ACP", "version": "0.1.0",
             "distribution": {"binary": binary}},
            {"id": "npx-only", "name": "Npx Only",
             "distribution": {"npx": {"package": "npx-only"}}}
        ]
    }))
    .unwrap()
}

struct Harness {
    daemon: common::Running,
    client: Client,
    data: DataDir,
    log: PathBuf,
    dir: PathBuf,
}

fn test_dir(name: &str) -> PathBuf {
    let dir = scratch_base().join(format!("acp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn harness(name: &str, scenario: &str) -> Harness {
    let data = data_dir(&format!("acp-{name}"));
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
    let dir = test_dir(name);
    let log = dir.join("agent.log");
    let driver = CliTurnDriver::with_lookup(
        data.clone(),
        Arc::clone(&store),
        AgentLookup {
            path: Some(lookup_path()),
            registry: Some(registry(scenario, &log)),
        },
    );
    let mut cfg = config(&data);
    cfg.turn_driver = Some(Arc::new(driver));
    let daemon = start(cfg, store).await;
    let client = Client::connect(&daemon.data, "acp-test").await.unwrap();
    Harness {
        daemon,
        client,
        data,
        log,
        dir,
    }
}

impl Harness {
    fn calls(&self, method: &str) -> usize {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.split(' ').next() == Some(method))
            .count()
    }
}

fn row<'a>(engines: &'a [EngineInfo], id: &str) -> &'a EngineInfo {
    let id = agent(id);
    engines
        .iter()
        .find(|info| info.is(EngineKind::Acp, Some(&id)))
        .unwrap_or_else(|| panic!("no row for {id}: {engines:?}"))
}

fn state(info: &EngineInfo) -> &AgentState {
    &info.acp.as_ref().unwrap().state
}

fn select(id: &str, category: &str, current: &str, values: &[&str]) -> ConfigOption {
    ConfigOption {
        id: id.to_owned(),
        name: id.to_owned(),
        category: Some(category.to_owned()),
        current: current.to_owned(),
        values: values
            .iter()
            .map(|value| ConfigValue {
                value: (*value).to_owned(),
                name: value.to_uppercase(),
                description: None,
            })
            .collect(),
    }
}

fn rejected(result: Result<(Vec<EngineInfo>, bool), ClientError>) -> IpcErrorCode {
    match result {
        Err(ClientError::Rejected(err)) => err.code,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[tokio::test]
async fn engines_list_registry_and_user_agents_with_cached_options() {
    let h = harness("list", "normal").await;
    let cache = OptionsCache {
        read_at_ms: forge_core::now_ms(),
        version: Some("9.9.9".into()),
        load_session: true,
        auth_methods: Vec::new(),
        options: vec![
            select(
                "model",
                "model",
                "fake-small",
                &["fake-small", "fake-large"],
            ),
            select(
                "effort",
                "thought_level",
                "high",
                &["low", "high", "xhigh", "default"],
            ),
            select("mode", "mode", "build", &["build", "plan", "bypass"]),
        ],
    };
    let options_dir = h.data.acp().join("options");
    std::fs::create_dir_all(&options_dir).unwrap();
    std::fs::write(
        options_dir.join("fake-acp.json"),
        serde_json::to_vec(&cache).unwrap(),
    )
    .unwrap();

    let engines = h.client.engines().await.unwrap();
    let fake = row(&engines, "fake-acp");
    assert!(fake.installed);
    assert_eq!(fake.version.as_deref(), Some("9.9.9"));
    assert_eq!(state(fake), &AgentState::Ready);
    assert_eq!(fake.models_source, Some(ModelSource::Engine));
    let ids: Vec<&str> = fake.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["fake-small", "fake-large"]);
    let efforts: Vec<&str> = fake.models[0]
        .efforts
        .iter()
        .map(EffortLevel::as_str)
        .collect();
    assert_eq!(efforts, ["low", "high", "xhigh", "default"]);
    assert_eq!(
        fake.models[0]
            .default_effort
            .as_ref()
            .map(EffortLevel::as_str),
        Some("high")
    );
    assert_eq!(fake.acp.as_ref().unwrap().options.len(), 3);

    let npx = row(&engines, "npx-only");
    assert!(!npx.installed);
    assert_eq!(
        state(npx),
        &AgentState::NotInstalled {
            runner: Some("npx".into())
        }
    );
    assert!(
        engines
            .iter()
            .filter(|info| info.kind != EngineKind::Acp)
            .all(|info| !info.installed),
        "no native CLI is on the test PATH"
    );

    let (engines, _) = h
        .client
        .add_agent(UserAgent {
            name: "My Agent".into(),
            command: fake_exe().to_string_lossy().into_owned(),
            args: vec!["normal".into()],
        })
        .await
        .unwrap();
    let mine = row(&engines, "user-my-agent");
    assert!(mine.installed);
    assert_eq!(state(mine), &AgentState::Unread);
    assert_eq!(mine.acp.as_ref().unwrap().origin, AgentOrigin::User);
    assert_eq!(mine.acp.as_ref().unwrap().name, "My Agent");

    for bad in [
        UserAgent {
            name: " ".into(),
            command: fake_exe().to_string_lossy().into_owned(),
            args: Vec::new(),
        },
        UserAgent {
            name: "Missing".into(),
            command: "no-such-agent-cli".into(),
            args: Vec::new(),
        },
        UserAgent {
            name: "Relative".into(),
            command: "bin/agent".into(),
            args: Vec::new(),
        },
        UserAgent {
            name: "Too many".into(),
            command: fake_exe().to_string_lossy().into_owned(),
            args: vec!["x".into(); 17],
        },
    ] {
        assert_eq!(
            rejected(h.client.add_agent(bad).await),
            IpcErrorCode::BadInput
        );
    }

    let (engines, _) = h.client.remove_agent(agent("user-my-agent")).await.unwrap();
    let gone = agent("user-my-agent");
    assert!(
        !engines
            .iter()
            .any(|info| info.is(EngineKind::Acp, Some(&gone)))
    );
    assert_eq!(
        rejected(h.client.remove_agent(agent("user-my-agent")).await),
        IpcErrorCode::BadInput
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn read_agent_options_probes_once_then_serves_the_cache() {
    let h = harness("probe", "normal").await;
    let engines = h.client.engines().await.unwrap();
    assert_eq!(state(row(&engines, "fake-acp")), &AgentState::Unread);

    let (engines, _) = h
        .client
        .read_agent_options(agent("fake-acp"), None)
        .await
        .unwrap();
    let fake = row(&engines, "fake-acp");
    assert_eq!(state(fake), &AgentState::Ready);
    assert_eq!(fake.version.as_deref(), Some("1.2.3"));
    assert_eq!(
        fake.models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["fake-small", "fake-large"]
    );
    assert!(fake.acp.as_ref().unwrap().options_read_at_ms.is_some());
    assert!(h.data.acp().join("scratch").is_dir());
    assert!(h.data.acp().join("options").join("fake-acp.json").is_file());
    assert_eq!(h.calls("initialize"), 1);
    assert_eq!(h.calls("session/new"), 1);

    let (engines, _) = h
        .client
        .read_agent_options(agent("fake-acp"), None)
        .await
        .unwrap();
    assert_eq!(state(row(&engines, "fake-acp")), &AgentState::Ready);
    assert_eq!(
        h.calls("initialize"),
        1,
        "the second read is served from the cache"
    );

    h.client
        .add_agent(UserAgent {
            name: "Signed Out".into(),
            command: fake_exe().to_string_lossy().into_owned(),
            args: vec!["auth-fail".into()],
        })
        .await
        .unwrap();
    let (engines, _) = h
        .client
        .read_agent_options(agent("user-signed-out"), None)
        .await
        .unwrap();
    assert_eq!(
        state(row(&engines, "user-signed-out")),
        &AgentState::NotSignedIn {
            methods: vec!["Log in with Fake".into(), "API key".into()]
        }
    );
    assert_eq!(
        rejected(h.client.read_agent_options(agent("npx-only"), None).await),
        IpcErrorCode::BadInput
    );
    h.daemon.stop().await.unwrap();
}

async fn run_turn(client: &mut Client, start: StartTurn) -> Vec<(String, serde_json::Value)> {
    client.start_turn(start).await.unwrap();
    let mut events = Vec::new();
    loop {
        let (_, event) = tokio::time::timeout(Duration::from_secs(30), client.next_event())
            .await
            .expect("event timed out")
            .unwrap();
        let end = event.kind == "turn.ended";
        events.push((event.kind, event.payload));
        if end {
            return events;
        }
    }
}

fn payload<'a>(events: &'a [(String, serde_json::Value)], kind: &str) -> &'a serde_json::Value {
    events
        .iter()
        .find(|(k, _)| k == kind)
        .map(|(_, payload)| payload)
        .unwrap_or_else(|| panic!("no {kind}: {events:?}"))
}

#[tokio::test]
async fn acp_turn_runs_end_to_end_through_turn_service() {
    let mut h = harness("turn", "normal").await;
    let root = h.dir.join("project");
    std::fs::create_dir_all(&root).unwrap();
    let (project, _) = h.client.open_project(root).await.unwrap();
    let session = h.client.create_session(project.id).await.unwrap();
    h.client
        .subscribe(None, Some(Topic::session(session.session.id)))
        .await
        .unwrap();
    let mut selection = AcpSelection::new(agent("fake-acp"));
    selection.options.insert("speed".into(), "ultrafast".into());
    let start = StartTurn {
        session: session.session.id,
        prompt: "say hello".into(),
        mode: AgentMode::Build,
        engine: EngineKind::Acp,
        model: Some(ModelId::try_from("fake-large").unwrap()),
        effort: Some(EffortLevel::try_from("high").unwrap()),
        attachments: Vec::new(),
        approves_plan: None,
        acp: Some(selection),
    };

    let first = run_turn(&mut h.client, start.clone()).await;
    assert_eq!(payload(&first, "turn.started")["agent"], "fake-acp");
    let text: String = first
        .iter()
        .filter(|(kind, _)| kind == "engine.text_delta")
        .filter_map(|(_, payload)| payload["text"].as_str())
        .collect();
    assert!(text.contains("Hello world"), "{text}");
    let end: TurnEnd =
        serde_json::from_value(payload(&first, "turn.ended")["end"].clone()).unwrap();
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    assert_eq!(
        payload(&first, "turn.ended")["usage"]["cost_usd_micros"],
        12_500
    );
    let log = std::fs::read_to_string(&h.log).unwrap();
    for applied in [
        r#""configId":"model""#,
        r#""value":"fake-large""#,
        r#""value":"high""#,
        r#""value":"ultrafast""#,
    ] {
        assert!(log.contains(applied), "{applied} not sent: {log}");
    }

    let second = run_turn(&mut h.client, start).await;
    assert_eq!(payload(&second, "turn.started")["agent"], "fake-acp");
    assert_eq!(
        h.calls("session/load"),
        1,
        "the next turn loads the session"
    );
    assert_eq!(h.calls("session/new"), 1);
    assert_eq!(
        payload(&second, "turn.ended")["usage"]["cost_usd_micros"],
        0,
        "cost is per turn, not the session total"
    );
    let cached = h.data.acp().join("options").join("fake-acp.json");
    assert!(
        cached.is_file(),
        "a real turn keeps the options cache fresh"
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn start_turn_rejects_acp_without_an_agent() {
    let h = harness("reject", "normal").await;
    let root = h.dir.join("project");
    std::fs::create_dir_all(&root).unwrap();
    let (project, _) = h.client.open_project(root).await.unwrap();
    let session = h.client.create_session(project.id).await.unwrap();
    let start = StartTurn {
        session: session.session.id,
        prompt: "hi".into(),
        mode: AgentMode::Build,
        engine: EngineKind::Acp,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    };
    let code = |result: Result<forge_core::agent::TurnId, ClientError>| match result {
        Err(ClientError::Rejected(err)) => err.code,
        other => panic!("expected a rejection, got {other:?}"),
    };
    assert_eq!(
        code(h.client.start_turn(start.clone()).await),
        IpcErrorCode::BadInput
    );
    let claude_with_agent = StartTurn {
        engine: EngineKind::Claude,
        acp: Some(AcpSelection::new(agent("fake-acp"))),
        ..start
    };
    assert_eq!(
        code(h.client.start_turn(claude_with_agent).await),
        IpcErrorCode::BadInput
    );
    assert!(!h.log.exists(), "no agent process was started");
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn registry_is_fetched_only_while_the_switch_is_on() {
    let data = data_dir("acp-registry");
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
    let dir = test_dir("registry");
    let fetched = registry("normal", &dir.join("agent.log"));
    let calls = Arc::new(AtomicUsize::new(0));
    let fetch = || {
        let calls = Arc::clone(&calls);
        let bytes = fetched.clone();
        move || async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, String>(bytes)
        }
    };

    forge_daemon::model_lists::set_switch(&store, false)
        .await
        .unwrap();
    assert!(!refresh_registry_if_due(&data, &store, fetch()).await);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "off means no fetch");
    assert!(!data.acp().join("registry.json").exists());

    forge_daemon::model_lists::set_switch(&store, true)
        .await
        .unwrap();
    assert!(refresh_registry_if_due(&data, &store, fetch()).await);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(data.acp().join("registry.json").is_file());
    assert!(!refresh_registry_if_due(&data, &store, fetch()).await);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "at most once a day");

    let failing = || async { Err::<Vec<u8>, String>("offline".into()) };
    std::fs::write(
        data.acp().join("registry.json"),
        serde_json::to_vec(&json!({
            "fetched_at_ms": 0,
            "registry": serde_json::from_slice::<serde_json::Value>(&fetched).unwrap(),
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(!refresh_registry_if_due(&data, &store, failing).await);

    let driver = CliTurnDriver::with_lookup(
        data.clone(),
        Arc::clone(&store),
        AgentLookup {
            path: Some(lookup_path()),
            registry: None,
        },
    );
    let rows = driver.acp_agents().rows().await;
    let fake = row(&rows, "fake-acp");
    assert!(fake.installed, "the kept copy is used after a failed fetch");
}
