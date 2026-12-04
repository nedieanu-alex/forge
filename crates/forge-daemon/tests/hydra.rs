#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{data_dir, scratch_base};
use forge_core::SessionId;
use forge_core::acp::AgentId;
use forge_core::agent::{AgentMode, SessionPatch, SessionSettings, StartTurn};
use forge_core::engine::{
    Capabilities, EngineEvent, EngineKind, EngineSessionId, ResumeToken, TokenUsage, TurnEnd,
};
use forge_core::hydra::{
    Actor, CreateHead, HeadCall, HeadPhase, HeadReply, MergeOutcome, RoleId, WaitHeads, WaitMode,
};
use forge_core::ipc::EngineInfo;
use forge_daemon::acp_agents::AgentLookup;
use forge_daemon::hub::EventHub;
use forge_daemon::hydra_wire::{DaemonHeadTurns, HubHeadEvents};
use forge_daemon::turns::{
    DrivenTurn, LeadMcp, TurnDriver, TurnDriverError, TurnInterrupt, TurnService,
};
use forge_daemon::{BusyCounter, CliTurnDriver};
use forge_engines::backend::{BoxFuture, TurnMode, TurnRequest};
use forge_git::Checkpointer;
use forge_hydra::{HeadService, HeadServiceError};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
use forge_store::{SqliteStore, Store};
use tokio::sync::mpsc;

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

#[derive(Debug)]
struct FakeDriver {
    requests: Mutex<Vec<(PathBuf, EngineKind, TurnRequest)>>,
    interrupt_count: AtomicUsize,
    next_token: AtomicUsize,
}

impl FakeDriver {
    fn new() -> Self {
        Self {
            requests: Mutex::new(Vec::new()),
            interrupt_count: AtomicUsize::new(0),
            next_token: AtomicUsize::new(0),
        }
    }

    fn requests(&self) -> Vec<(PathBuf, EngineKind, TurnRequest)> {
        self.requests.lock().unwrap().clone()
    }
}

struct FakeInterrupt {
    tx: mpsc::Sender<EngineEvent>,
    already: AtomicBool,
    count: Arc<AtomicUsize>,
}

impl TurnInterrupt for FakeInterrupt {
    fn interrupt(&self) {
        if self.already.swap(true, Ordering::SeqCst) {
            return;
        }
        self.count.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.try_send(EngineEvent::Exited {
            outcome: TurnEnd::Interrupted,
        });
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
        Box::pin(async move {
            if req.prompt.contains("FAILSTART") {
                return Err(TurnDriverError::NoEngine);
            }
            self.requests
                .lock()
                .unwrap()
                .push((project.to_path_buf(), engine, req.clone()));
            let (tx, rx) = mpsc::channel(32);
            let interrupt_count = Arc::new(AtomicUsize::new(0));
            let interrupt: Arc<dyn TurnInterrupt> = Arc::new(FakeInterrupt {
                tx: tx.clone(),
                already: AtomicBool::new(false),
                count: Arc::clone(&interrupt_count),
            });
            self.interrupt_count.fetch_add(0, Ordering::SeqCst);
            let n = self.next_token.fetch_add(1, Ordering::SeqCst) + 1;
            if req.prompt.contains("escape") {
                if let Some(root) = project.ancestors().nth(3) {
                    std::fs::write(root.join("escaped.txt"), "escape").unwrap();
                }
            } else if req.prompt.contains("write-file") {
                std::fs::write(project.join(format!("head-{n}.txt")), format!("head {n}")).unwrap();
            }
            tx.send(EngineEvent::SessionStarted {
                engine,
                session_id: EngineSessionId::new(format!("engine-session-{n}")),
                resume: Some(ResumeToken::new(format!("resume-{n}"))),
                model: None,
            })
            .await
            .unwrap();
            if !req.prompt.contains("HANGTURN") {
                tx.send(EngineEvent::TextFinal {
                    text: format!("done {n}"),
                })
                .await
                .unwrap();
                tx.send(EngineEvent::Usage {
                    usage: TokenUsage::default(),
                })
                .await
                .unwrap();
                tx.send(EngineEvent::Exited {
                    outcome: TurnEnd::Completed { exit_code: Some(0) },
                })
                .await
                .unwrap();
            }
            Ok(DrivenTurn {
                events: rx,
                interrupt,
            })
        })
    }
}

struct Harness {
    service: HeadService,
    turns: TurnService,
    store: Arc<SqliteStore>,
    driver: Arc<FakeDriver>,
    root: PathBuf,
    lead: SessionId,
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = scratch_base().join(format!(
        "hydra-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-b", "main"]);
    std::fs::write(root.join("base.txt"), "base").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    root
}

fn services(
    data: &DataDir,
    store: Arc<SqliteStore>,
    driver: Arc<dyn TurnDriver>,
) -> (TurnService, HeadService) {
    let hub = Arc::new(EventHub::new(store.clone(), 128));
    let fence = ProcessFence::for_data(data).unwrap();
    let checkpointer =
        Checkpointer::new(fence, data.tmp_dir().unwrap().join("checkpoints")).unwrap();
    let turns = TurnService::new(
        store.clone(),
        hub.clone(),
        driver,
        checkpointer,
        BusyCounter::new(),
    );
    turns.configure_lead_mcp(LeadMcp {
        exe: PathBuf::from("forge-test"),
        data_dir: data.root().to_path_buf(),
        max_wait_s: 55,
    });
    let git_fence = ProcessFence::for_data(data).unwrap();
    let worktrees =
        forge_git::Worktrees::new(git_fence, data.tmp_dir().unwrap().join("heads")).unwrap();
    let service = HeadService::new(
        store,
        worktrees,
        Arc::new(DaemonHeadTurns::new(turns.clone())),
        Arc::new(HubHeadEvents::new(hub)),
    );
    (turns, service)
}

fn lead_session(store: &SqliteStore, root: &Path, recipe: &str) -> SessionId {
    let project = store.upsert_project(root, "hydra-test").unwrap();
    let session = store.create_session(project.id, "lead").unwrap();
    let settings = SessionSettings {
        pair: Some(forge_core::hydra::RecipeId::try_from(recipe).unwrap()),
        ..SessionSettings::default()
    };
    store
        .update_session(
            session.id,
            &SessionPatch {
                title: None,
                settings: Some(settings),
            },
        )
        .unwrap();
    session.id
}

async fn harness(name: &str) -> Harness {
    let root = repo(name);
    let data = data_dir(&format!("hydra-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
    let driver = Arc::new(FakeDriver::new());
    let (turns, service) = services(&data, store.clone(), driver.clone());
    let lead = lead_session(&store, &root, "opus-codex");
    Harness {
        service,
        turns,
        store,
        driver,
        root,
        lead,
    }
}

fn create(role: &str, brief: &str) -> HeadCall {
    HeadCall::Create(CreateHead {
        role: RoleId::try_from(role).unwrap(),
        brief: brief.to_owned(),
        name: None,
    })
}

async fn call(h: &Harness, call: HeadCall) -> HeadReply {
    h.service.call(Actor::Lead(h.lead), call).await.unwrap()
}

const SETTLE_BUDGET_S: u32 = 55;
const POLL_DEADLINE: Duration = Duration::from_secs(60);

async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let started = Instant::now();
    while started.elapsed() < POLL_DEADLINE {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("gave up after {POLL_DEADLINE:?} waiting for {what}");
}

async fn wait_heads(
    h: &Harness,
    ids: Option<Vec<forge_core::hydra::HeadId>>,
    mode: WaitMode,
) -> forge_core::hydra::WaitResult {
    match call(
        h,
        HeadCall::Wait(WaitHeads {
            ids,
            mode,
            budget_s: Some(SETTLE_BUDGET_S),
        }),
    )
    .await
    {
        HeadReply::Waited(result) if result.timed_out => {
            panic!("heads did not settle within {SETTLE_BUDGET_S}s: {result:?}")
        }
        HeadReply::Waited(result) => result,
        other => panic!("unexpected wait reply: {other:?}"),
    }
}

async fn wait_all(
    h: &Harness,
    ids: Option<Vec<forge_core::hydra::HeadId>>,
) -> forge_core::hydra::WaitResult {
    wait_heads(h, ids, WaitMode::All).await
}

async fn wait_any(
    h: &Harness,
    ids: Option<Vec<forge_core::hydra::HeadId>>,
) -> forge_core::hydra::WaitResult {
    wait_heads(h, ids, WaitMode::Any).await
}

async fn created(h: &Harness, role: &str, brief: &str) -> forge_core::hydra::HeadRow {
    match call(h, create(role, brief)).await {
        HeadReply::Created(row) => row,
        other => panic!("unexpected create reply: {other:?}"),
    }
}

fn start_prompt(session: SessionId, prompt: &str, engine: EngineKind) -> StartTurn {
    StartTurn {
        session,
        prompt: prompt.to_owned(),
        mode: AgentMode::Build,
        engine,
        model: None,
        effort: None,
        attachments: Vec::new(),
        approves_plan: None,
        acp: None,
    }
}

#[tokio::test]
async fn create_spawns_head_in_own_worktree() {
    let h = harness("create").await;
    let row = created(&h, "worker", "write-file").await;
    assert!(
        row.branch
            .as_deref()
            .is_some_and(|b| b.starts_with("forge/head/"))
    );
    let worktree = h.root.join(".forge/worktrees").join(row.slug.as_str());
    assert!(worktree.join("base.txt").exists());
    wait_all(&h, Some(vec![row.id])).await;
    let requests = h.driver.requests();
    let head_req = requests
        .iter()
        .find(|(_, engine, _)| *engine == EngineKind::Codex)
        .unwrap();
    assert_eq!(head_req.0, worktree);
    assert_eq!(head_req.2.mode, TurnMode::Build);
    assert!(worktree.read_dir().unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("head-")
    }));
}

#[tokio::test]
async fn create_rolls_back_when_worktree_add_fails() {
    let h = harness("create-rollback").await;
    let occupied = h.root.join(".forge/worktrees/h1-worker");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("occupied.txt"), "already here").unwrap();
    let project = h.store.session_row(h.lead).unwrap().session.project;
    let sessions_before = h.store.sessions(project).unwrap().len();

    let err = h
        .service
        .call(Actor::Lead(h.lead), create("worker", "write-file"))
        .await
        .unwrap_err();

    assert!(matches!(err, HeadServiceError::Git(_)));
    assert!(h.store.heads(h.lead).unwrap().is_empty());
    assert_eq!(h.store.sessions(project).unwrap().len(), sessions_before);
}

#[tokio::test]
async fn create_rolls_back_when_turn_start_fails() {
    let h = harness("create-start-rollback").await;
    let project = h.store.session_row(h.lead).unwrap().session.project;
    let sessions_before = h.store.sessions(project).unwrap().len();

    let err = h
        .service
        .call(Actor::Lead(h.lead), create("worker", "FAILSTART"))
        .await
        .unwrap_err();

    assert!(matches!(err, HeadServiceError::Turn(_)));
    assert!(h.store.heads(h.lead).unwrap().is_empty());
    assert_eq!(h.store.sessions(project).unwrap().len(), sessions_before);
    assert!(!h.root.join(".forge/worktrees/h1-worker").exists());
}

#[tokio::test]
async fn two_leads_same_slug_get_distinct_worktrees() {
    let h = harness("project-wide-slugs").await;
    let project = h.store.session_row(h.lead).unwrap().session.project;
    let second_lead = h.store.create_session(project, "lead two").unwrap();
    let settings = SessionSettings {
        pair: Some(forge_core::hydra::RecipeId::try_from("opus-codex").unwrap()),
        ..SessionSettings::default()
    };
    h.store
        .update_session(
            second_lead.id,
            &SessionPatch {
                title: None,
                settings: Some(settings),
            },
        )
        .unwrap();
    let named = |name: &str| {
        HeadCall::Create(CreateHead {
            role: RoleId::try_from("worker").unwrap(),
            brief: "write-file".to_owned(),
            name: Some(name.to_owned()),
        })
    };

    let one = match call(&h, named("auth")).await {
        HeadReply::Created(row) => row,
        other => panic!("unexpected first create reply: {other:?}"),
    };
    let two = match h
        .service
        .call(Actor::Lead(second_lead.id), named("auth"))
        .await
        .unwrap()
    {
        HeadReply::Created(row) => row,
        other => panic!("unexpected second create reply: {other:?}"),
    };

    assert_ne!(one.slug, two.slug);
    let first_path = h.root.join(".forge/worktrees").join(one.slug.as_str());
    let second_path = h.root.join(".forge/worktrees").join(two.slug.as_str());
    assert_ne!(first_path, second_path);
    assert!(first_path.exists());
    assert!(second_path.exists());
}

#[tokio::test]
async fn turn_end_git_error_marks_head_failed_not_running() {
    let h = harness("turn-end-git-error").await;
    let row = created(&h, "worker", "HANGTURN").await;
    let worktree = h.root.join(".forge/worktrees").join(row.slug.as_str());
    std::fs::remove_dir_all(&worktree).unwrap();

    call(&h, HeadCall::Interrupt { head: row.id }).await;
    let result = wait_all(&h, Some(vec![row.id])).await;

    assert!(!result.timed_out);
    let settled = result
        .settled
        .iter()
        .find(|summary| summary.row.id == row.id)
        .unwrap();
    assert_eq!(settled.row.phase, HeadPhase::Failed);
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.kind == forge_core::hydra::NoticeKind::Failed)
    );
}

#[tokio::test]
async fn close_keeps_ref_to_deleted_head_branch() {
    let h = harness("close-keeps-ref").await;
    let row = created(&h, "worker", "write-file").await;
    wait_all(&h, Some(vec![row.id])).await;
    let branch = h.store.head(row.id).unwrap().branch.unwrap();
    let tip = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["rev-parse", &branch])
        .output()
        .unwrap();
    assert!(tip.status.success());
    let tip = String::from_utf8_lossy(&tip.stdout).trim().to_owned();

    call(
        &h,
        HeadCall::Close {
            head: row.id,
            discard: true,
        },
    )
    .await;

    let keep = format!("refs/forge/heads-closed/{}", row.id.0);
    let kept = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["rev-parse", "--verify", &keep])
        .output()
        .unwrap();
    assert!(kept.status.success(), "keep ref {keep} must exist");
    assert_eq!(String::from_utf8_lossy(&kept.stdout).trim(), tip);
    let branch_ref = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["rev-parse", "--verify", &branch])
        .output()
        .unwrap();
    assert!(!branch_ref.status.success());
}

#[tokio::test]
async fn create_over_cap_is_refused() {
    let h = harness("cap").await;
    created(&h, "worker", "HANGTURN one").await;
    created(&h, "worker", "HANGTURN two").await;
    let err = h
        .service
        .call(Actor::Lead(h.lead), create("worker", "HANGTURN three"))
        .await
        .unwrap_err();
    assert!(
        matches!(err, HeadServiceError::Refused(message) if message.contains("pair allows 2 heads"))
    );
}

#[tokio::test]
async fn reader_head_runs_in_lead_checkout_read_only() {
    let h = harness("reader").await;
    let row = created(&h, "reviewer", "review this").await;
    assert_eq!(row.branch, None);
    assert!(
        !h.root
            .join(".forge/worktrees")
            .join(row.slug.as_str())
            .exists()
    );
    wait_all(&h, Some(vec![row.id])).await;
    let requests = h.driver.requests();
    let head_req = requests
        .iter()
        .find(|(_, engine, _)| *engine == EngineKind::Codex)
        .unwrap();
    assert_eq!(head_req.0, h.root);
    assert_eq!(head_req.2.mode, TurnMode::ReadOnly);
}

#[tokio::test]
async fn read_only_head_uses_its_recipe_model() {
    let h = harness("reader-model").await;
    let mut settings = h.store.session_row(h.lead).unwrap().settings;
    settings.pair = Some(forge_core::hydra::RecipeId::try_from("opus-sonnet").unwrap());
    h.store
        .update_session(
            h.lead,
            &SessionPatch {
                settings: Some(settings),
                ..SessionPatch::default()
            },
        )
        .unwrap();
    let row = created(&h, "reviewer", "review this").await;
    wait_all(&h, Some(vec![row.id])).await;
    let requests = h.driver.requests();
    let head_req = requests
        .iter()
        .find(|(_, engine, _)| *engine == EngineKind::Claude)
        .unwrap();
    assert_eq!(head_req.2.model.as_deref(), Some("sonnet"));
    assert_eq!(head_req.2.mode, TurnMode::ReadOnly);
}

#[tokio::test]
async fn wait_any_returns_first_finished() {
    let h = harness("wait-any").await;
    let done = created(&h, "worker", "write-file").await;
    let hanging = created(&h, "worker", "HANGTURN").await;
    let result = wait_any(&h, None).await;
    assert_eq!(result.settled.len(), 1);
    assert_eq!(result.settled[0].row.id, done.id);
    assert!(result.pending.contains(&hanging.id));
}

#[tokio::test]
async fn stats_stream_while_head_is_running() {
    let h = harness("live-stats").await;
    let row = created(&h, "worker", "write-file HANGTURN").await;
    eventually("a live stats event for the running head", || async {
        let events = h
            .store
            .events_after(None, Some(&forge_core::Topic::heads(h.lead)), 200)
            .unwrap();
        events.iter().any(|event| {
            matches!(
                serde_json::from_value::<forge_core::hydra::HeadEvent>(event.payload.clone()),
                Ok(forge_core::hydra::HeadEvent::Stats { head, added, .. })
                    if head == row.id && added > 0
            )
        })
    })
    .await;
    call(&h, HeadCall::Interrupt { head: row.id }).await;
}

#[tokio::test]
async fn send_resumes_head_session() {
    let h = harness("send").await;
    let row = created(&h, "worker", "write-file").await;
    wait_all(&h, Some(vec![row.id])).await;
    let reply = call(
        &h,
        HeadCall::Send {
            head: row.id,
            message: "write-file again".into(),
        },
    )
    .await;
    assert!(matches!(reply, HeadReply::Sent(_)));
    wait_all(&h, Some(vec![row.id])).await;
    let head_requests: Vec<_> = h
        .driver
        .requests()
        .into_iter()
        .filter(|(_, engine, _)| *engine == EngineKind::Codex)
        .collect();
    assert_eq!(head_requests.len(), 2);
    assert!(head_requests[1].2.resume.is_some());
}

#[tokio::test]
async fn interrupt_pauses_head_and_notifies_lead() {
    let h = harness("interrupt").await;
    let row = created(&h, "worker", "HANGTURN").await;
    let reply = call(&h, HeadCall::Interrupt { head: row.id }).await;
    assert!(matches!(reply, HeadReply::Interrupted(_)), "{reply:?}");
    let result = wait_any(&h, None).await;
    assert_eq!(result.settled[0].row.phase, HeadPhase::Paused);
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.text.contains("was interrupted"))
    );
}

#[tokio::test]
async fn heads_survive_lead_turn_interrupt() {
    let h = harness("survive").await;
    let lead_turn = h
        .turns
        .start_turn(start_prompt(h.lead, "HANGTURN lead", EngineKind::Claude))
        .await
        .unwrap();
    let head = created(&h, "worker", "HANGTURN head").await;
    h.turns.interrupt_turn(lead_turn).await;
    eventually("the lead turn to end", || async {
        h.store
            .turns(h.lead)
            .unwrap()
            .last()
            .is_some_and(|turn| turn.ended_ms.is_some())
    })
    .await;
    match call(&h, HeadCall::List).await {
        HeadReply::Listed(view) => assert_eq!(view.heads[0].phase, HeadPhase::Running),
        other => panic!("unexpected list: {other:?}"),
    }
    call(&h, HeadCall::Interrupt { head: head.id }).await;
}

#[tokio::test]
async fn close_keeps_unmerged_branch() {
    let h = harness("close").await;
    let row = created(&h, "worker", "write-file").await;
    wait_all(&h, Some(vec![row.id])).await;
    let branch = h.store.head(row.id).unwrap().branch.unwrap();
    call(
        &h,
        HeadCall::Close {
            head: row.id,
            discard: false,
        },
    )
    .await;
    let out = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["branch", "--list", &branch])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains(&branch));
    assert!(
        !h.root
            .join(".forge/worktrees")
            .join(row.slug.as_str())
            .exists()
    );
}

#[tokio::test]
async fn merge_lands_two_heads_uncommitted() {
    let h = harness("merge-two").await;
    let one = created(&h, "worker", "write-file one").await;
    let two = created(&h, "tester", "write-file two").await;
    wait_all(&h, Some(vec![one.id, two.id])).await;
    for head in [one.id, two.id] {
        let merged = call(&h, HeadCall::Merge { head }).await;
        assert!(matches!(
            merged,
            HeadReply::Merged(MergeOutcome::Merged { .. })
        ));
    }
    assert!(
        h.root
            .read_dir()
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().starts_with("head-"))
    );
    let status = Command::new("git")
        .arg("-C")
        .arg(&h.root)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&status.stdout).trim().is_empty());
}

#[tokio::test]
async fn escape_is_reported_and_fails_head() {
    let h = harness("escape").await;
    let row = created(&h, "worker", "escape").await;
    let result = wait_all(&h, Some(vec![row.id])).await;
    assert_eq!(result.settled[0].row.phase, HeadPhase::Escaped);
    assert!(
        result
            .notices
            .iter()
            .any(|notice| notice.text.contains("outside its fence"))
    );
    let err = h
        .service
        .call(Actor::Lead(h.lead), HeadCall::Merge { head: row.id })
        .await
        .unwrap_err();
    assert!(matches!(err, HeadServiceError::MergeRefused(_)));
}

#[tokio::test]
async fn next_lead_prompt_carries_head_notices() {
    let h = harness("notices").await;
    let row = created(&h, "worker", "write-file").await;
    eventually("the head's finish notice", || async {
        !h.store.undelivered_notices(h.lead).unwrap().is_empty()
    })
    .await;
    h.turns
        .start_turn(start_prompt(h.lead, "continue", EngineKind::Claude))
        .await
        .unwrap();
    eventually("the lead request to be recorded", || async {
        h.driver
            .requests()
            .iter()
            .any(|(_, engine, _)| *engine == EngineKind::Claude)
    })
    .await;
    let requests = h.driver.requests();
    let (_, _, req) = requests
        .iter()
        .find(|(_, engine, _)| *engine == EngineKind::Claude)
        .unwrap();
    assert!(req.prompt.contains("Hydra head notices:"));
    assert!(
        req.prompt
            .contains(&format!("Head {} (worker) finished", row.id.0))
    );
}

#[tokio::test]
async fn running_head_marks_project_busy_for_repo_ops() {
    let h = harness("repo-busy-head").await;
    let row = created(&h, "worker", "HANGTURN").await;
    let project = h.store.session_row(h.lead).unwrap().session.project;
    assert!(h.turns.project_busy(project).await);
    call(&h, HeadCall::Interrupt { head: row.id }).await;
    eventually("the interrupted head to free the project", || async {
        !h.turns.project_busy(project).await
    })
    .await;
}

#[tokio::test]
async fn only_lead_capability_can_call_heads() {
    let h = harness("capability").await;
    let turn = h
        .turns
        .start_turn(start_prompt(h.lead, "HANGTURN lead", EngineKind::Claude))
        .await
        .unwrap();
    let caps = h.turns.head_caps();
    let cap = h
        .driver
        .requests()
        .iter()
        .find(|(_, engine, _)| *engine == EngineKind::Claude)
        .and_then(|(_, _, req)| req.mcp.clone())
        .map(|mcp| mcp.cap)
        .expect("pair lead Build turn has MCP cap");
    assert_eq!(caps.lead(&cap), Some(h.lead));
    assert!(matches!(
        h.service
            .call(Actor::Lead(h.lead), HeadCall::List)
            .await
            .unwrap(),
        HeadReply::Listed(_)
    ));
    let unknown = forge_core::hydra::McpCap::try_from("0123456789abcdef0123456789abcdef").unwrap();
    assert_eq!(caps.lead(&unknown), None);
    h.turns.interrupt_turn(turn).await;
    eventually(
        "the capability to be revoked when the lead turn ends",
        || async { caps.lead(&cap).is_none() },
    )
    .await;
}

fn opencode_registry(log: &Path) -> Vec<u8> {
    let platform = forge_engines::acp::agents::platform_key().unwrap();
    let mut binary = serde_json::Map::new();
    binary.insert(
        platform.to_owned(),
        serde_json::json!({
            "archive": "https://example.invalid/fake.zip",
            "cmd": "./forge-daemon-fake-acp.exe",
            "args": ["normal", "--log", log.to_string_lossy()],
        }),
    );
    serde_json::to_vec(&serde_json::json!({
        "version": "1.0.0",
        "agents": [{"id": "opencode", "name": "OpenCode", "version": "0.1.0",
                    "distribution": {"binary": binary}}]
    }))
    .unwrap()
}

#[tokio::test]
async fn opus_opencode_recipe_heads_run_through_acp() {
    let root = repo("acp-opencode");
    let log = root.with_extension("agent.log");
    let data = data_dir("hydra-acp-opencode");
    let store = Arc::new(SqliteStore::open(&data.db_path()).unwrap());
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_forge-daemon-fake-acp"));
    let pathext = OsString::from(if cfg!(windows) { ".EXE" } else { "" });
    let driver = CliTurnDriver::with_lookup(
        data.clone(),
        store.clone(),
        AgentLookup {
            path: Some((fake.parent().unwrap().as_os_str().to_owned(), pathext)),
            registry: Some(opencode_registry(&log)),
        },
    );
    let (_turns, service) = services(&data, store.clone(), Arc::new(driver));
    let lead = lead_session(&store, &root, "opus-opencode");
    let opencode = AgentId::try_from("opencode").unwrap();

    let row = match service
        .call(Actor::Lead(lead), create("worker", "say hello"))
        .await
        .unwrap()
    {
        HeadReply::Created(row) => row,
        other => panic!("unexpected create reply: {other:?}"),
    };
    assert_eq!(row.spec.engine, EngineKind::Acp);
    assert_eq!(row.spec.agent.as_ref(), Some(&opencode));

    let waited = match service
        .call(
            Actor::Lead(lead),
            HeadCall::Wait(WaitHeads {
                ids: Some(vec![row.id]),
                mode: WaitMode::All,
                budget_s: Some(30),
            }),
        )
        .await
        .unwrap()
    {
        HeadReply::Waited(result) => result,
        other => panic!("unexpected wait reply: {other:?}"),
    };
    assert!(!waited.timed_out, "{waited:?}");
    let summary = &waited.settled[0];
    assert_eq!(summary.row.phase, HeadPhase::Done, "{waited:?}");
    assert!(
        summary.last_message.contains("Hello world"),
        "{}",
        summary.last_message
    );

    let settings = store.session_row(row.session).unwrap().settings;
    assert_eq!(settings.engine, EngineKind::Acp);
    assert_eq!(settings.acp.map(|acp| acp.agent), Some(opencode.clone()));
    let turns = store.turns(row.session).unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].engine, EngineKind::Acp);
    assert_eq!(turns[0].agent.as_ref(), Some(&opencode));
    let calls = std::fs::read_to_string(&log).unwrap();
    for method in ["session/new", "session/prompt"] {
        assert!(
            calls
                .lines()
                .any(|line| line.split(' ').next() == Some(method)),
            "{method} not called: {calls}"
        );
    }
}
