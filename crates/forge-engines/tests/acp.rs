#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use forge_core::acp::{AgentId, ConfigOption, ConfigValue};
use forge_core::agent::AgentMode;
use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, ResumeToken, TimeoutKind, TurnEnd,
};
use forge_engines::acp::policy::{
    FsDenied, PermissionChoice, PermissionDecision, PermissionRequest, confine, decide_permission,
    read_only_mode,
};
use forge_engines::acp::{AcpBackend, AcpError, AcpLaunch, OptionsSink, probe};
use forge_engines::backend::{AcpTurn, EngineBackend, TimeoutPolicy, Turn, TurnMode, TurnRequest};
use forge_engines::resolve::ResolvedProgram;
use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

type Seen = Arc<Mutex<Vec<Vec<ConfigOption>>>>;

struct Fixture {
    dir: PathBuf,
    root: PathBuf,
    log: PathBuf,
    fence: ProcessFence,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("forge-acp-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("project");
        std::fs::create_dir_all(&root).expect("create project");
        std::fs::write(root.join("notes.txt"), "one\ntwo\nthree\n").expect("write notes");
        let project = ProjectDirs::open(&root).expect("open project");
        let fence = ProcessFence::for_project_with(&project, &|_| None).expect("fence");
        Fixture {
            log: dir.join("agent.log"),
            dir,
            root,
            fence,
        }
    }

    fn launch(&self, scenario: &str) -> AcpLaunch {
        AcpLaunch {
            agent: agent(),
            name: "Fake ACP".to_owned(),
            program: ResolvedProgram::Native {
                executable: PathBuf::from(env!("CARGO_BIN_EXE_forge-fake-acp")),
            },
            args: vec![
                scenario.to_owned(),
                "--log".to_owned(),
                self.log.to_string_lossy().into_owned(),
            ],
        }
    }

    fn backend(&self, scenario: &str) -> (AcpBackend, Seen) {
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let sink: OptionsSink = Arc::new(move |id: &AgentId, options: &[ConfigOption]| {
            assert_eq!(id.as_str(), "fake-acp");
            record.lock().unwrap().push(options.to_vec());
        });
        let backend = AcpBackend::new(
            self.launch(scenario),
            self.fence.clone(),
            self.root.clone(),
            sink,
        );
        (backend, seen)
    }

    fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn methods(&self) -> Vec<String> {
        self.log_lines()
            .iter()
            .map(|line| line.split(' ').next().unwrap_or_default().to_owned())
            .collect()
    }
}

fn agent() -> AgentId {
    AgentId::try_from("fake-acp").expect("agent id")
}

fn request(mode: TurnMode, prompt: &str) -> TurnRequest {
    TurnRequest {
        prompt: prompt.to_owned(),
        model: None,
        resume: None,
        mode,
        effort: None,
        timeouts: TimeoutPolicy {
            idle: Duration::from_secs(10),
            ceiling: Duration::from_secs(30),
            kill_grace: Duration::from_secs(2),
        },
        mcp: None,
        acp: Some(AcpTurn {
            agent: agent(),
            model: None,
            effort: None,
            options: BTreeMap::new(),
            forge_mode: if mode == TurnMode::Build {
                AgentMode::Build
            } else {
                AgentMode::Plan
            },
        }),
    }
}

async fn drain(turn: &mut Turn) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    while let Some(event) = tokio::time::timeout(Duration::from_secs(20), turn.next_event())
        .await
        .expect("event stream timed out")
    {
        events.push(event);
    }
    events
}

async fn run(backend: &AcpBackend, req: TurnRequest) -> (Vec<EngineEvent>, TurnEnd) {
    let mut turn = backend.start_turn(req).await.expect("start turn");
    let events = drain(&mut turn).await;
    let end = turn.wait().await.expect("turn end");
    assert_exited_once(&events, end);
    (events, end)
}

fn assert_exited_once(events: &[EngineEvent], end: TurnEnd) {
    let exits: Vec<&EngineEvent> = events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Exited { .. }))
        .collect();
    assert_eq!(exits.len(), 1, "{events:#?}");
    assert_eq!(events.last(), Some(&EngineEvent::Exited { outcome: end }));
}

fn text(events: &[EngineEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn notices(events: &[EngineEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Error {
                message,
                recoverable: true,
                ..
            } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn session_started(events: &[EngineEvent]) -> (Option<ResumeToken>, Option<String>) {
    events
        .iter()
        .find_map(|event| match event {
            EngineEvent::SessionStarted {
                engine,
                resume,
                model,
                ..
            } => {
                assert_eq!(*engine, EngineKind::Acp);
                Some((resume.clone(), model.clone()))
            }
            _ => None,
        })
        .expect("session started")
}

#[tokio::test]
async fn acp_usage_update_reports_context_and_window() {
    let fx = Fixture::new("context");
    let (backend, _seen) = fx.backend("normal");
    let (events, _end) = run(&backend, request(TurnMode::Build, "hi")).await;
    let contexts: Vec<(u64, Option<u64>)> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ContextUsed { tokens, window } => Some((*tokens, *window)),
            _ => None,
        })
        .collect();
    assert_eq!(contexts, [(1000, Some(200_000))]);
}

#[tokio::test]
async fn acp_turn_streams_text_thinking_and_tools_then_exits_once() {
    let fx = Fixture::new("normal");
    let (backend, seen) = fx.backend("normal");
    assert_eq!(backend.kind(), EngineKind::Acp);
    let (events, end) = run(&backend, request(TurnMode::Build, "hi")).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });

    let (resume, model) = session_started(&events);
    assert_eq!(resume, Some(ResumeToken::new("fake-session-1")));
    assert_eq!(model.as_deref(), Some("fake-small"));
    assert!(
        matches!(events.first(), Some(EngineEvent::SessionStarted { .. })),
        "{events:#?}"
    );

    let stream: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::ThinkingDelta { text } => Some(format!("think {text}")),
            EngineEvent::TextDelta { text } => Some(format!("text {text}")),
            EngineEvent::ToolCallStarted {
                id,
                name,
                input_summary,
            } => {
                assert!(
                    id != "t1" || input_summary.as_str().contains("notes.txt"),
                    "{input_summary:?}"
                );
                Some(format!("start {id} {name}"))
            }
            EngineEvent::ToolCallEnded {
                id,
                is_error,
                output_summary,
            } => Some(format!(
                "end {id} {is_error} {}",
                output_summary
                    .as_ref()
                    .map(|s| s.as_str())
                    .unwrap_or_default()
            )),
            EngineEvent::Usage { usage } => Some(format!("cost {:?}", usage.cost_usd_micros)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stream,
        [
            "think pondering",
            "text Hello ",
            "start t1 Read notes.txt",
            "end t1 false notes body",
            "start t2 Run tests",
            "end t2 true exit 1",
            "text world",
            "text [image]",
            "cost Some(12500)",
        ]
    );
    assert!(notices(&events).is_empty(), "{events:#?}");
    assert_eq!(
        fx.methods(),
        ["initialize", "session/new", "session/prompt"],
        "{:#?}",
        fx.log_lines()
    );
    let first = seen
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("options published");
    assert_eq!(first.len(), 4, "boolean option is skipped: {first:#?}");
}

#[tokio::test]
async fn noisy_stderr_agent_still_answers() {
    let fx = Fixture::new("noisy");
    let (backend, _) = fx.backend("noisy-stderr");
    let (events, end) = run(&backend, request(TurnMode::Build, "hi")).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    assert_eq!(text(&events), "Hello world[image]");
}

#[tokio::test]
async fn interrupt_sends_cancel_and_answers_pending_permission_cancelled() {
    let fx = Fixture::new("interrupt");
    let (backend, _) = fx.backend("stall");
    let mut turn = backend
        .start_turn(request(TurnMode::Build, "hi"))
        .await
        .expect("start turn");
    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), turn.next_event())
            .await
            .expect("event stream timed out")
            .expect("stream open");
        let working = event
            == EngineEvent::TextDelta {
                text: "working".to_owned(),
            };
        events.push(event);
        if working {
            break;
        }
    }
    turn.control().interrupt();
    turn.control().interrupt();
    events.extend(drain(&mut turn).await);
    let end = turn.wait().await.expect("turn end");
    assert_eq!(end, TurnEnd::Interrupted);
    assert_exited_once(&events, end);
    assert!(
        text(&events).contains("permission after cancel: cancelled"),
        "{events:#?}"
    );
    let methods = fx.methods();
    assert_eq!(
        methods.iter().filter(|m| *m == "session/cancel").count(),
        1,
        "{methods:?}"
    );
}

#[tokio::test]
async fn resume_uses_session_load_and_drops_replayed_history() {
    let fx = Fixture::new("resume");
    let (backend, _) = fx.backend("load-replay");
    let mut req = request(TurnMode::Build, "hi");
    req.resume = Some(ResumeToken::new("old-session-7"));
    let (events, end) = run(&backend, req).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    let all = format!("{events:?}");
    assert!(
        !all.contains("old history") && !all.contains("old-tool"),
        "{events:#?}"
    );
    assert_eq!(text(&events), "Hello world[image]");
    assert_eq!(
        session_started(&events).0,
        Some(ResumeToken::new("old-session-7"))
    );
    let methods = fx.methods();
    assert!(methods.contains(&"session/load".to_owned()), "{methods:?}");
    assert!(!methods.contains(&"session/new".to_owned()), "{methods:?}");
    assert!(
        fx.log_lines()
            .iter()
            .any(|line| line.contains("old-session-7"))
    );
}

#[tokio::test]
async fn failed_load_starts_fresh_with_a_notice() {
    let fx = Fixture::new("load-fail");
    let (backend, _) = fx.backend("load-fail");
    let mut req = request(TurnMode::Build, "hi");
    req.resume = Some(ResumeToken::new("gone"));
    let (events, end) = run(&backend, req).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    assert_eq!(
        notices(&events),
        ["Fake ACP could not resume its session; this turn starts fresh"]
    );
    assert_eq!(
        session_started(&events).0,
        Some(ResumeToken::new("fake-session-1"))
    );
    assert_eq!(
        fx.methods()[..3],
        ["initialize", "session/load", "session/new"]
    );
}

#[tokio::test]
async fn options_are_applied_by_category_after_session_new() {
    let fx = Fixture::new("options");
    let found = probe(&fx.launch("options"), &fx.fence, &fx.root)
        .await
        .expect("probe");
    assert_eq!(found.version.as_deref(), Some("1.2.3"));
    assert!(found.load_session);
    assert_eq!(found.auth_methods, ["Log in with Fake", "API key"]);
    let speed = found
        .options
        .iter()
        .find(|o| o.id == "speed")
        .expect("speed");
    assert_eq!(speed.category.as_deref(), Some("model_config"));
    let values: Vec<&str> = speed.values.iter().map(|v| v.value.as_str()).collect();
    assert_eq!(values, ["standard", "ultrafast"]);
    assert_eq!(fx.methods(), ["initialize", "session/new"]);
    std::fs::remove_file(&fx.log).expect("reset log");

    let (backend, seen) = fx.backend("options");
    let mut req = request(TurnMode::Build, "hi");
    let acp = req.acp.as_mut().expect("acp");
    acp.model = Some("fake-large".to_owned());
    acp.effort = Some("high".to_owned());
    acp.options
        .insert("speed".to_owned(), "ultrafast".to_owned());
    acp.options
        .insert("mode".to_owned(), "bad-value".to_owned());
    acp.options.insert("missing".to_owned(), "x".to_owned());
    let (events, end) = run(&backend, req).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    assert_eq!(
        text(&events),
        "applied: model=fake-large effort=high speed=ultrafast"
    );
    assert_eq!(session_started(&events).1.as_deref(), Some("fake-large"));
    assert_eq!(
        notices(&events),
        [
            "Fake ACP does not offer missing x; it uses its default",
            "Fake ACP rejected mode bad-value; it uses its default",
        ]
    );
    let methods = fx.methods();
    let new = methods
        .iter()
        .position(|m| m == "session/new")
        .expect("session/new");
    let first_set = methods
        .iter()
        .position(|m| m == "session/set_config_option")
        .expect("set");
    assert!(new < first_set, "{methods:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 4, "after session/new and each accepted set");
    let last = seen.last().expect("last");
    let current = |id: &str| last.iter().find(|o| o.id == id).map(|o| o.current.clone());
    assert_eq!(current("model").as_deref(), Some("fake-large"));
    assert_eq!(current("speed").as_deref(), Some("ultrafast"));
}

#[tokio::test]
async fn plan_turn_picks_plan_mode_and_rejects_writes() {
    let fx = Fixture::new("plan");
    let (backend, _) = fx.backend("permission");
    let mut req = request(TurnMode::ReadOnly, "make a plan");
    req.acp
        .as_mut()
        .expect("acp")
        .options
        .insert("mode".to_owned(), "bypass".to_owned());
    let (events, end) = run(&backend, req).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    assert!(
        fx.log_lines()
            .iter()
            .any(|line| line.starts_with("session/set_config_option")
                && line.contains("\"value\":\"plan\"")),
        "{:#?}",
        fx.log_lines()
    );
    assert!(!fx.log_lines().iter().any(|line| line.contains("bypass")));
    let said = text(&events);
    assert!(said.contains("permission p1: reject"), "{said}");
    assert!(said.contains("permission p2: reject"), "{said}");
    assert!(said.contains("write inside: error Forge refused"), "{said}");
    assert!(said.contains("read notes line 2: two\n"), "{said}");
    assert!(!fx.root.join("inside.txt").exists());
    assert!(!fx.dir.join("outside.txt").exists());
    let notices = notices(&events);
    assert!(
        notices
            .iter()
            .any(|n| n.starts_with("Forge refused Edit inside.txt: edit is not allowed")),
        "{notices:#?}"
    );

    std::fs::remove_file(&fx.log).expect("reset log");
    let (events, end) = run(&backend, request(TurnMode::Build, "do it")).await;
    assert_eq!(end, TurnEnd::Completed { exit_code: None });
    let said = text(&events);
    assert!(said.contains("permission p1: once"), "{said}");
    assert!(said.contains("permission p2: reject"), "{said}");
    assert!(said.contains("write inside: ok"), "{said}");
    assert!(
        said.contains("write outside: error Forge refused"),
        "{said}"
    );
    assert_eq!(
        std::fs::read_to_string(fx.root.join("inside.txt")).expect("inside written"),
        "written inside"
    );
    assert!(!fx.dir.join("outside.txt").exists());
}

fn perm(kind: &str, locations: &[&Path]) -> PermissionRequest {
    PermissionRequest {
        title: "Tool".to_owned(),
        kind: Some(kind.to_owned()),
        locations: locations.iter().map(|p| p.to_path_buf()).collect(),
        options: ["allow_always", "allow_once", "reject_once"]
            .iter()
            .map(|kind| PermissionChoice {
                id: format!("opt-{kind}"),
                kind: (*kind).to_owned(),
            })
            .collect(),
    }
}

fn allowed(decision: &PermissionDecision) -> bool {
    match decision {
        PermissionDecision::Allow { option_id } => {
            assert_eq!(option_id, "opt-allow_once");
            true
        }
        PermissionDecision::Reject { option_id, notice } => {
            assert_eq!(option_id.as_deref(), Some("opt-reject_once"));
            assert!(notice.starts_with("Forge refused Tool: "), "{notice}");
            false
        }
    }
}

#[test]
fn permission_and_fs_policy_table() {
    let fx = Fixture::new("policy");
    let root = fx.root.as_path();
    let inside = root.join("src").join("new.rs");
    let outside = fx.dir.join("elsewhere.txt");
    std::fs::write(&outside, "x").expect("outside file");
    let dotdot = root.join("..").join("elsewhere.txt");
    let git = root.join(".git").join("config");

    let table: [(TurnMode, &str, &[&Path], bool); 12] = [
        (TurnMode::Build, "edit", &[&inside], true),
        (TurnMode::Build, "execute", &[], true),
        (TurnMode::Build, "edit", &[&outside], false),
        (TurnMode::Build, "edit", &[&inside, &outside], false),
        (TurnMode::Build, "read", &[&dotdot], false),
        (TurnMode::Build, "edit", &[Path::new("relative.txt")], false),
        (TurnMode::Build, "edit", &[&git], false),
        (TurnMode::ReadOnly, "read", &[&inside], true),
        (TurnMode::ReadOnly, "search", &[], true),
        (TurnMode::ReadOnly, "edit", &[&inside], false),
        (TurnMode::ReadOnly, "execute", &[], false),
        (TurnMode::ReadOnly, "other", &[], false),
    ];
    for (mode, kind, locations, expected) in table {
        let decision = decide_permission(mode, root, &perm(kind, locations));
        assert_eq!(
            allowed(&decision),
            expected,
            "{mode:?} {kind} {locations:?}"
        );
    }
    let mut only_always = perm("edit", &[&inside]);
    only_always.options.retain(|o| o.kind == "allow_always");
    assert_eq!(
        decide_permission(TurnMode::Build, root, &only_always),
        PermissionDecision::Reject {
            option_id: None,
            notice: "Forge refused Tool: the agent offered no one-time approval".to_owned()
        }
    );

    assert!(confine(root, &root.join("notes.txt"), false).is_ok());
    assert!(confine(root, &inside, true).is_ok());
    assert_eq!(confine(root, &outside, false), Err(FsDenied::Outside));
    assert_eq!(confine(root, &dotdot, true), Err(FsDenied::Outside));
    assert_eq!(
        confine(root, Path::new("notes.txt"), false),
        Err(FsDenied::NotAbsolute)
    );
    assert_eq!(confine(root, &git, true), Err(FsDenied::Protected(".git")));
    assert_eq!(
        confine(root, &root.join(".FORGE").join("x"), true),
        Err(FsDenied::Protected(".forge"))
    );
    assert!(
        confine(root, &git, false).is_err(),
        "missing file cannot be read"
    );

    let link = root.join("link");
    if symlink_dir(&fx.dir, &link) {
        assert_eq!(
            confine(root, &link.join("elsewhere.txt"), false),
            Err(FsDenied::Outside)
        );
        assert_eq!(
            confine(root, &link.join("new.txt"), true),
            Err(FsDenied::Outside)
        );
    } else {
        eprintln!("symlink row skipped: this account cannot create symlinks");
    }

    let value = |value: &str, name: &str| ConfigValue {
        value: value.to_owned(),
        name: name.to_owned(),
        description: None,
    };
    let modes = vec![ConfigOption {
        id: "agent".to_owned(),
        name: "Mode".to_owned(),
        category: Some("mode".to_owned()),
        current: "code".to_owned(),
        values: vec![
            value("code", "Code"),
            value("yolo-plan", "Plan"),
            value("ask", "Ask"),
            value("p", "Plan"),
        ],
    }];
    assert_eq!(read_only_mode(&modes, AgentMode::Build), None);
    assert_eq!(
        read_only_mode(&modes, AgentMode::Plan),
        Some(("agent".to_owned(), "p".to_owned()))
    );
    assert_eq!(
        read_only_mode(&modes, AgentMode::Ask),
        Some(("agent".to_owned(), "ask".to_owned()))
    );
    assert_eq!(read_only_mode(&modes[..0], AgentMode::Plan), None);
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    if std::os::windows::fs::symlink_dir(target, link).is_ok() {
        return true;
    }
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let mut cmd = std::process::Command::new(PathBuf::from(root).join("System32\\cmd.exe"));
    cmd.args(["/d", "/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    forge_paths::os::hide_child_console(&mut cmd);
    cmd.status().is_ok_and(|status| status.success())
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[tokio::test]
async fn signed_out_agent_reports_auth_naming_its_methods() {
    let fx = Fixture::new("auth");
    let (backend, _) = fx.backend("auth-fail");
    let (events, end) = run(&backend, request(TurnMode::Build, "hi")).await;
    assert_eq!(
        end,
        TurnEnd::Failed {
            kind: EngineErrorKind::Auth
        }
    );
    assert!(events.contains(&EngineEvent::Error {
        kind: EngineErrorKind::Auth,
        message: "Fake ACP is not signed in. Sign in with Fake ACP (Log in with Fake, API key), then send again."
            .to_owned(),
        recoverable: false,
    }));
    match probe(&fx.launch("auth-fail"), &fx.fence, &fx.root).await {
        Err(AcpError::NotSignedIn { methods }) => {
            assert_eq!(methods, ["Log in with Fake", "API key"])
        }
        other => panic!("expected NotSignedIn, got {other:?}"),
    }
}

#[tokio::test]
async fn silent_agent_times_out_with_stderr_tail() {
    let fx = Fixture::new("silent");
    let (backend, _) = fx.backend("silent");
    let mut req = request(TurnMode::Build, "hi");
    req.timeouts.idle = Duration::from_secs(1);
    let (events, end) = run(&backend, req).await;
    assert_eq!(
        end,
        TurnEnd::TimedOut {
            kind: TimeoutKind::Idle
        }
    );
    let message = events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Error {
                kind: EngineErrorKind::Timeout,
                message,
                recoverable: false,
            } => Some(message.clone()),
            _ => None,
        })
        .expect("timeout error");
    assert!(message.contains("initialize"), "{message}");
    assert!(message.contains("fake-acp: thinking about it"), "{message}");
}

#[tokio::test]
#[ignore = "runs the real Devin and OpenCode agents installed on this PC"]
async fn live_probe_devin_and_opencode() {
    use forge_engines::acp::agents::{PINNED_REGISTRY, find_agents, parse_registry};
    use forge_engines::detect::CliDetector;

    let fx = Fixture::new("live");
    let project = ProjectDirs::open(&fx.root).expect("open project");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let catalogue = parse_registry(PINNED_REGISTRY).expect("pinned registry");
    let found = find_agents(&catalogue, &[], &CliDetector::new(fence.clone()));
    for id in ["devin", "opencode"] {
        let Some(launch) = found
            .iter()
            .find(|row| row.agent.as_str() == id)
            .and_then(|row| row.launch.clone())
        else {
            eprintln!("live_probe {id}: not installed");
            continue;
        };
        let started = std::time::Instant::now();
        match probe(&launch, &fence, &fx.root).await {
            Ok(found) => {
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                for option in &found.options {
                    let key = format!(
                        "{}:{}",
                        option.category.as_deref().unwrap_or("-"),
                        option.id
                    );
                    *counts.entry(key).or_default() += option.values.len();
                }
                eprintln!(
                    "live_probe {id}: {:?} in {} ms, version {:?}, loadSession {}, auth {:?}, options {counts:?}",
                    launch.program,
                    started.elapsed().as_millis(),
                    found.version,
                    found.load_session,
                    found.auth_methods,
                );
            }
            Err(err) => eprintln!(
                "live_probe {id}: failed after {} ms: {err}",
                started.elapsed().as_millis()
            ),
        }
    }
}
