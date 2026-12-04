use super::projects::PROJECTS;
use super::sessions::{SESSION_CREATE, SESSIONS};
use crate::browser::describe;
use crate::hydra::{HeadCall, McpCap};
use crate::index::IndexCall;
use crate::ipc::Request;
use crate::ipc_browser::{BrowserAdmin, BrowserRequest};
use crate::ipc_repo::{RepoRequest, StageOp};
use crate::ipc_term::TermRequest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exposure {
    Action(&'static str),
    Resource(&'static str),
    NativeTool(&'static str),
    LaterAction(&'static str),
    LaterResource(&'static str),
    NotForAgents(NotForAgents),
    Door,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotForAgents {
    Transport,
    WindowHost,
    LiveStream,
    PeopleOnly,
    Admin,
    Install,
    Desktop,
    UserTabs,
}

impl NotForAgents {
    pub fn reason(self) -> &'static str {
        match self {
            NotForAgents::Transport => "IPC plumbing",
            NotForAgents::WindowHost => "the Forge window's own link to the daemon",
            NotForAgents::LiveStream => "a live stream for the window, not a call",
            NotForAgents::PeopleOnly => "the user's controls over agents",
            NotForAgents::Admin => "network or permission switch; people only",
            NotForAgents::Install => "downloads happen only when a person asks (rule 3)",
            NotForAgents::Desktop => "opens the OS file manager",
            NotForAgents::UserTabs => "agents use their own tab through browser_*",
        }
    }
}

pub mod later {
    pub const PROJECT_OPEN: &str = "project.open";
    pub const SESSION_UPDATE: &str = "session.update";
    pub const SESSION_DELETE: &str = "session.delete";
    pub const SESSION_SEND: &str = "session.send";
    pub const SESSION_INTERRUPT: &str = "session.interrupt";
    pub const SESSION_REWIND: &str = "session.rewind";
    pub const ENGINES: &str = "engines";
    pub const ENGINE_OPTIONS: &str = "engine.options";
    pub const REPO_BLOB: &str = "repo.blob";
    pub const REPO_STATUS: &str = "repo.status";
    pub const REPO_DIFF: &str = "repo.diff";
    pub const REPO_BRANCHES: &str = "repo.branches";
    pub const REPO_STAGE: &str = "repo.stage";
    pub const REPO_UNSTAGE: &str = "repo.unstage";
    pub const REPO_DISCARD: &str = "repo.discard";
    pub const REPO_COMMIT: &str = "repo.commit";
    pub const REPO_BRANCH_CREATE: &str = "repo.branch.create";
    pub const REPO_BRANCH_SWITCH: &str = "repo.branch.switch";
    pub const INDEX_STATUS: &str = "index.status";
    pub const INDEX_REFRESH: &str = "index.refresh";
    pub const HEAD_DIFF: &str = "head.diff";
    pub const TERMINAL_OPEN: &str = "terminal.open";
    pub const TERMINAL_CLOSE: &str = "terminal.close";
    pub const TERMINAL_INPUT: &str = "terminal.input";
    pub const TERMINALS: &str = "terminals";
    pub const TERMINAL_OUTPUT: &str = "terminal.output";
    pub const TERMINAL: &str = "terminal";
    pub const BROWSER_TABS: &str = "browser.tabs";
    pub const BROWSER_TAB_CLOSE: &str = "browser.tab.close";

    pub const ALL: &[&str] = &[
        PROJECT_OPEN,
        SESSION_UPDATE,
        SESSION_DELETE,
        SESSION_SEND,
        SESSION_INTERRUPT,
        SESSION_REWIND,
        ENGINES,
        ENGINE_OPTIONS,
        REPO_BLOB,
        REPO_STATUS,
        REPO_DIFF,
        REPO_BRANCHES,
        REPO_STAGE,
        REPO_UNSTAGE,
        REPO_DISCARD,
        REPO_COMMIT,
        REPO_BRANCH_CREATE,
        REPO_BRANCH_SWITCH,
        INDEX_STATUS,
        INDEX_REFRESH,
        HEAD_DIFF,
        TERMINAL_OPEN,
        TERMINAL_CLOSE,
        TERMINAL_INPUT,
        TERMINALS,
        TERMINAL_OUTPUT,
        TERMINAL,
        BROWSER_TABS,
        BROWSER_TAB_CLOSE,
    ];
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
pub fn exposure(req: &Request) -> Exposure {
    use Exposure::{Action, Door, LaterAction, LaterResource, Resource};
    match req {
        Request::Ping
        | Request::Status
        | Request::Publish { .. }
        | Request::Subscribe { .. }
        | Request::Unsubscribe { .. } => Exposure::NotForAgents(NotForAgents::Transport),
        Request::ListProjects => Resource(PROJECTS),
        Request::ListSessions { .. } => Resource(SESSIONS),
        Request::CreateSession { .. } => Action(SESSION_CREATE),
        Request::OpenProject { .. } => LaterAction(later::PROJECT_OPEN),
        Request::UpdateSession { .. } => LaterAction(later::SESSION_UPDATE),
        Request::DeleteSession { .. } => LaterAction(later::SESSION_DELETE),
        Request::StartTurn(_) => LaterAction(later::SESSION_SEND),
        Request::InterruptTurn { .. } => LaterAction(later::SESSION_INTERRUPT),
        Request::Rewind { .. } => LaterAction(later::SESSION_REWIND),
        Request::Engines => LaterResource(later::ENGINES),
        Request::ReadAgentOptions { .. } => LaterResource(later::ENGINE_OPTIONS),
        Request::SetModelUpdates { .. }
        | Request::AddAgent { .. }
        | Request::RemoveAgent { .. }
        | Request::Shutdown => Exposure::NotForAgents(NotForAgents::Admin),
        Request::Repo(repo) => repo_exposure(repo),
        Request::Index { call, .. } => index_exposure(call),
        Request::Heads { call, .. } => heads_exposure(call),
        Request::Term { request } => term_exposure(request),
        Request::Browser { request, .. } => browser_exposure(request),
        Request::Act { .. } | Request::Read { .. } | Request::Wait { .. } | Request::Ui { .. } => {
            Door
        }
        Request::UiHost | Request::UiAnswer { .. } => {
            Exposure::NotForAgents(NotForAgents::WindowHost)
        }
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
pub fn request_cap(req: &Request) -> Option<&McpCap> {
    match req {
        Request::Index { cap, .. }
        | Request::Heads { cap, .. }
        | Request::Browser { cap, .. }
        | Request::Act { cap, .. }
        | Request::Read { cap, .. }
        | Request::Wait { cap, .. }
        | Request::Ui { cap, .. } => cap.as_ref(),
        Request::Ping
        | Request::Status
        | Request::Publish { .. }
        | Request::Subscribe { .. }
        | Request::Unsubscribe { .. }
        | Request::OpenProject { .. }
        | Request::ListProjects
        | Request::ListSessions { .. }
        | Request::CreateSession { .. }
        | Request::UpdateSession { .. }
        | Request::DeleteSession { .. }
        | Request::Engines
        | Request::SetModelUpdates { .. }
        | Request::ReadAgentOptions { .. }
        | Request::AddAgent { .. }
        | Request::RemoveAgent { .. }
        | Request::StartTurn(_)
        | Request::InterruptTurn { .. }
        | Request::Rewind { .. }
        | Request::Repo(_)
        | Request::Shutdown
        | Request::Term { .. }
        | Request::UiHost
        | Request::UiAnswer { .. } => None,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn repo_exposure(req: &RepoRequest) -> Exposure {
    match req {
        RepoRequest::Blob { .. } => Exposure::LaterResource(later::REPO_BLOB),
        RepoRequest::Status { .. } => Exposure::LaterResource(later::REPO_STATUS),
        RepoRequest::Diff { .. } => Exposure::LaterResource(later::REPO_DIFF),
        RepoRequest::Branches { .. } => Exposure::LaterResource(later::REPO_BRANCHES),
        RepoRequest::Stage { mutation, .. } => Exposure::LaterAction(match mutation {
            StageOp::StageFile { .. } | StageOp::StageHunk { .. } => later::REPO_STAGE,
            StageOp::UnstageFile { .. } | StageOp::UnstageHunk { .. } => later::REPO_UNSTAGE,
            StageOp::DiscardFile { .. } | StageOp::DiscardHunk { .. } => later::REPO_DISCARD,
        }),
        RepoRequest::Commit { .. } => Exposure::LaterAction(later::REPO_COMMIT),
        RepoRequest::CreateBranch { .. } => Exposure::LaterAction(later::REPO_BRANCH_CREATE),
        RepoRequest::SwitchBranch { .. } => Exposure::LaterAction(later::REPO_BRANCH_SWITCH),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn index_exposure(call: &IndexCall) -> Exposure {
    match call {
        IndexCall::Status => Exposure::LaterResource(later::INDEX_STATUS),
        IndexCall::Refresh { .. } => Exposure::LaterAction(later::INDEX_REFRESH),
        IndexCall::SetAuto { .. } => Exposure::NotForAgents(NotForAgents::Admin),
        IndexCall::InstallPlan { .. } | IndexCall::Install { .. } => {
            Exposure::NotForAgents(NotForAgents::Install)
        }
        IndexCall::Explore { .. } => Exposure::NativeTool("codegraph_explore"),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn heads_exposure(call: &HeadCall) -> Exposure {
    match call {
        HeadCall::Create(_) => Exposure::NativeTool("subagent_create"),
        HeadCall::Wait(_) => Exposure::NativeTool("subagent_wait"),
        HeadCall::Send { .. } => Exposure::NativeTool("subagent_send"),
        HeadCall::List => Exposure::NativeTool("subagent_list"),
        HeadCall::Interrupt { .. } => Exposure::NativeTool("subagent_interrupt"),
        HeadCall::Close { .. } => Exposure::NativeTool("subagent_close"),
        HeadCall::Merge { .. } => Exposure::NativeTool("subagent_merge"),
        HeadCall::Diff { .. } => Exposure::LaterResource(later::HEAD_DIFF),
        HeadCall::Open { .. } => Exposure::NotForAgents(NotForAgents::Desktop),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn term_exposure(req: &TermRequest) -> Exposure {
    match req {
        TermRequest::Open { .. } => Exposure::LaterAction(later::TERMINAL_OPEN),
        TermRequest::Close { .. } => Exposure::LaterAction(later::TERMINAL_CLOSE),
        TermRequest::Input { .. } => Exposure::LaterAction(later::TERMINAL_INPUT),
        TermRequest::List { .. } => Exposure::LaterResource(later::TERMINALS),
        TermRequest::Snapshot { .. } => Exposure::LaterResource(later::TERMINAL_OUTPUT),
        TermRequest::State { .. } => Exposure::LaterResource(later::TERMINAL),
        TermRequest::Resize { .. } | TermRequest::Subscribe { .. } => {
            Exposure::NotForAgents(NotForAgents::LiveStream)
        }
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn browser_exposure(req: &BrowserRequest) -> Exposure {
    match req {
        BrowserRequest::Subscribe { .. } | BrowserRequest::Unsubscribe { .. } => {
            Exposure::NotForAgents(NotForAgents::Transport)
        }
        BrowserRequest::View { .. } => Exposure::LaterResource(later::BROWSER_TABS),
        BrowserRequest::Admin(BrowserAdmin::CloseTab { .. }) => {
            Exposure::LaterAction(later::BROWSER_TAB_CLOSE)
        }
        BrowserRequest::Admin(BrowserAdmin::SetEnabled { .. }) => {
            Exposure::NotForAgents(NotForAgents::Admin)
        }
        BrowserRequest::AgentCall { call } => Exposure::NativeTool(describe(call).0),
        BrowserRequest::Control { .. } | BrowserRequest::Steer { .. } => {
            Exposure::NotForAgents(NotForAgents::PeopleOnly)
        }
        BrowserRequest::Input { .. } => Exposure::NotForAgents(NotForAgents::LiveStream),
        BrowserRequest::Navigate { .. }
        | BrowserRequest::History { .. }
        | BrowserRequest::SetDevice { .. }
        | BrowserRequest::OpenUserTab { .. } => Exposure::NotForAgents(NotForAgents::UserTabs),
        BrowserRequest::HostViews
        | BrowserRequest::ViewFailed { .. }
        | BrowserRequest::Still { .. } => Exposure::NotForAgents(NotForAgents::WindowHost),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::browser::{BrowserCall, TabId};
    use crate::hydra::HeadId;
    use crate::ipc_term::TermId;
    use crate::surface::catalogue::catalogue;
    use crate::{ProjectId, SessionId};

    fn check(req: &Request, expected: Exposure) {
        let got = exposure(req);
        assert_eq!(got, expected, "{req:?}");
        let cat = catalogue();
        match got {
            Exposure::Action(id) => assert!(cat.action(id).is_ok(), "{id}"),
            Exposure::Resource(id) => assert!(cat.resource(id).is_ok(), "{id}"),
            Exposure::LaterAction(id) | Exposure::LaterResource(id) => {
                assert!(later::ALL.contains(&id), "{id} missing from later::ALL");
            }
            Exposure::NativeTool(name) => assert!(!name.is_empty()),
            Exposure::NotForAgents(why) => assert!(!why.reason().is_empty()),
            Exposure::Door => {}
        }
    }

    #[test]
    fn exposure_names_only_catalogue_ids() {
        let none = || Exposure::NotForAgents(NotForAgents::Transport);
        check(&Request::Ping, none());
        check(&Request::ListProjects, Exposure::Resource(PROJECTS));
        check(
            &Request::ListSessions {
                project: ProjectId(1),
            },
            Exposure::Resource(SESSIONS),
        );
        check(
            &Request::CreateSession {
                project: ProjectId(1),
            },
            Exposure::Action(SESSION_CREATE),
        );
        check(
            &Request::OpenProject {
                root: PathBuf::from("p"),
            },
            Exposure::LaterAction(later::PROJECT_OPEN),
        );
        check(&Request::Engines, Exposure::LaterResource(later::ENGINES));
        check(
            &Request::SetModelUpdates { on: true },
            Exposure::NotForAgents(NotForAgents::Admin),
        );
        check(
            &Request::Shutdown,
            Exposure::NotForAgents(NotForAgents::Admin),
        );
        check(
            &Request::Repo(RepoRequest::Status {
                project: ProjectId(1),
            }),
            Exposure::LaterResource(later::REPO_STATUS),
        );
        check(
            &Request::Repo(RepoRequest::Stage {
                project: ProjectId(1),
                mutation: StageOp::DiscardFile { path: "a".into() },
            }),
            Exposure::LaterAction(later::REPO_DISCARD),
        );
        check(
            &Request::Repo(RepoRequest::Commit {
                project: ProjectId(1),
                message: "m".into(),
            }),
            Exposure::LaterAction(later::REPO_COMMIT),
        );
        check(
            &Request::Index {
                cap: None,
                call: IndexCall::Refresh {
                    project: ProjectId(1),
                    full: false,
                },
            },
            Exposure::LaterAction(later::INDEX_REFRESH),
        );
        check(
            &Request::Index {
                cap: None,
                call: IndexCall::InstallPlan {
                    dest: PathBuf::from("d"),
                },
            },
            Exposure::NotForAgents(NotForAgents::Install),
        );
        check(
            &Request::Index {
                cap: None,
                call: IndexCall::SetAuto { auto: true },
            },
            Exposure::NotForAgents(NotForAgents::Admin),
        );
        check(
            &Request::Heads {
                cap: None,
                lead: Some(SessionId(1)),
                call: HeadCall::List,
            },
            Exposure::NativeTool("subagent_list"),
        );
        check(
            &Request::Heads {
                cap: None,
                lead: Some(SessionId(1)),
                call: HeadCall::Diff { head: HeadId(2) },
            },
            Exposure::LaterResource(later::HEAD_DIFF),
        );
        check(
            &Request::Heads {
                cap: None,
                lead: Some(SessionId(1)),
                call: HeadCall::Open { head: HeadId(2) },
            },
            Exposure::NotForAgents(NotForAgents::Desktop),
        );
        check(
            &Request::Term {
                request: TermRequest::Close {
                    terminal: TermId(1),
                },
            },
            Exposure::LaterAction(later::TERMINAL_CLOSE),
        );
        check(
            &Request::Term {
                request: TermRequest::Snapshot {
                    terminal: TermId(1),
                },
            },
            Exposure::LaterResource(later::TERMINAL_OUTPUT),
        );
        check(
            &Request::Term {
                request: TermRequest::Subscribe {
                    terminal: TermId(1),
                },
            },
            Exposure::NotForAgents(NotForAgents::LiveStream),
        );
        let browser = |request| Request::Browser { cap: None, request };
        check(
            &browser(BrowserRequest::AgentCall {
                call: Box::new(BrowserCall::Back),
            }),
            Exposure::NativeTool("browser_back"),
        );
        check(
            &browser(BrowserRequest::View {
                project: ProjectId(1),
            }),
            Exposure::LaterResource(later::BROWSER_TABS),
        );
        check(
            &browser(BrowserRequest::Admin(BrowserAdmin::CloseTab {
                tab: TabId(1),
            })),
            Exposure::LaterAction(later::BROWSER_TAB_CLOSE),
        );
        check(
            &browser(BrowserRequest::Admin(BrowserAdmin::SetEnabled {
                project: ProjectId(1),
                enabled: true,
            })),
            Exposure::NotForAgents(NotForAgents::Admin),
        );
        check(
            &browser(BrowserRequest::Steer {
                session: SessionId(1),
                text: "t".into(),
            }),
            Exposure::NotForAgents(NotForAgents::PeopleOnly),
        );
        check(
            &browser(BrowserRequest::OpenUserTab {
                project: ProjectId(1),
                url: None,
            }),
            Exposure::NotForAgents(NotForAgents::UserTabs),
        );
        check(
            &browser(BrowserRequest::HostViews),
            Exposure::NotForAgents(NotForAgents::WindowHost),
        );
        check(&browser(BrowserRequest::Unsubscribe { sub: 1 }), none());
        check(
            &Request::Wait {
                cap: None,
                topics: Vec::new(),
                session: None,
                budget_s: 1,
            },
            Exposure::Door,
        );
        check(
            &Request::Ui {
                cap: None,
                request: crate::ui_drive::UiRequest::Assert {
                    condition: crate::ui_drive::UiCondition::TextVisible("x".into()),
                },
            },
            Exposure::Door,
        );
        check(
            &Request::UiHost,
            Exposure::NotForAgents(NotForAgents::WindowHost),
        );
        check(
            &Request::UiAnswer {
                call: 1,
                result: Err(crate::ui_drive::UiError::Busy),
            },
            Exposure::NotForAgents(NotForAgents::WindowHost),
        );
    }

    #[test]
    fn later_entries_only_shrink() {
        assert!(later::ALL.len() <= 29, "{}", later::ALL.len());
        let mut ids = later::ALL.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), later::ALL.len(), "later ids must be unique");
        let cat = catalogue();
        for id in later::ALL {
            assert!(
                cat.action(id).is_err() && cat.resource(id).is_err(),
                "{id} is in the catalogue; remove it from later::ALL"
            );
        }
    }

    #[test]
    fn request_cap_finds_the_turn_capability() {
        let cap = McpCap::try_from("0123456789abcdef0123456789abcdef").ok();
        let act = Request::Act {
            cap: cap.clone(),
            action: SESSION_CREATE.into(),
            input: serde_json::Value::Null,
        };
        assert_eq!(request_cap(&act), cap.as_ref());
        assert_eq!(request_cap(&Request::ListProjects), None);
    }
}
