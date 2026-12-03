//! Sample data for headless tests and screenshots. It is never loaded by the real app.

use std::path::PathBuf;

use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
use forge_core::engine::{Capabilities, EngineKind};
use forge_core::ipc::EngineInfo;
use forge_core::{Project, ProjectId, Session, SessionId};

use crate::agent::FakePort;

/// One simplified transcript row. S4 replaces this with the real transcript model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleBlockKind {
    User,
    Tool,
    Assistant,
    Plan,
    Notice,
}

/// One simplified transcript row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleBlock {
    pub kind: SampleBlockKind,
    pub text: &'static str,
    pub lines: &'static [&'static str],
}

/// The sample project state shown by `--screenshot` and headless shell tests.
#[derive(Clone, Debug)]
pub struct SampleData {
    pub project: Project,
    pub branch: Option<String>,
    pub sessions: Vec<SessionRow>,
    pub selected: SessionId,
    pub transcript: Vec<SampleBlock>,
    pub agents_running: usize,
    pub engines: Vec<EngineInfo>,
}

fn session(id: i64, title: &str, status: SessionStatus, checkpoint: Option<u32>) -> SessionRow {
    SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(1),
            title: title.to_owned(),
            created_at_ms: 1_760_000_000_000 + id,
        },
        status,
        last_active_ms: 1_760_000_100_000 + id,
        checkpoint,
        settings: SessionSettings::default(),
    }
}

/// The deterministic sample session. These names and messages are sample data.
pub fn sample_data() -> SampleData {
    let capabilities = Capabilities {
        streaming_text: true,
        thinking: true,
        tool_calls: true,
        usage: true,
        exact_cost: true,
        resume: true,
        plan_usage: false,
        effort: true,
    };
    SampleData {
        project: Project {
            id: ProjectId(1),
            root: PathBuf::from("sample-project"),
            name: "nedware-v2".to_owned(),
            created_at_ms: 1_760_000_000_000,
        },
        branch: Some("main".to_owned()),
        sessions: vec![
            session(1, "Blog pagination", SessionStatus::Running, Some(4)),
            session(2, "Admin login flow", SessionStatus::PlanWaiting, Some(2)),
            session(3, "Contact validation", SessionStatus::Idle, Some(1)),
        ],
        selected: SessionId(1),
        transcript: vec![
            SampleBlock {
                kind: SampleBlockKind::User,
                text: "Add pagination to the blog list, 10 posts per page, with tests. Keep the URL shareable. Give each part its own head.",
                lines: &[],
            },
            SampleBlock {
                kind: SampleBlockKind::Tool,
                text: "Explored the code · 1 index query, 0 file reads · 0.4 s",
                lines: &[],
            },
            SampleBlock {
                kind: SampleBlockKind::Assistant,
                text: "The list comes from getPosts() in src/lib/posts.ts. Plan:",
                lines: &[],
            },
            SampleBlock {
                kind: SampleBlockKind::Plan,
                text: "Plan · 3 steps",
                lines: &[
                    "1. Paged query and ?page= param",
                    "2. Pager component and tests",
                    "3. Review both diffs, run checks, merge",
                ],
            },
            SampleBlock {
                kind: SampleBlockKind::Notice,
                text: "Spawned Head 1 (worker) and Head 2 (tester), each in its own worktree",
                lines: &[],
            },
            SampleBlock {
                kind: SampleBlockKind::Assistant,
                text: "Both are working. I'll review each diff as it finishes and ask before merging.",
                lines: &[],
            },
        ],
        agents_running: 3,
        engines: vec![EngineInfo {
            kind: EngineKind::Claude,
            command: "claude".to_owned(),
            installed: true,
            version: Some("sample".to_owned()),
            capabilities,
            model_choices: Vec::new(),
        }],
    }
}

/// A fake port preloaded with the sample project.
pub fn fake_port() -> FakePort {
    let sample = sample_data();
    FakePort::new().with_state(
        sample.project,
        sample.branch,
        sample.sessions,
        sample.engines,
    )
}
