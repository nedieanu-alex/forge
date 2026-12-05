use super::{
    browser, compact, editor, engines, handoff, heads, index, ledger, projects, repo, sessions,
    settings, terminal,
};
use crate::browser::describe;
use crate::hydra::{HeadCall, McpCap};
use crate::index::IndexCall;
use crate::ipc::Request;
use crate::ipc_browser::{BrowserAdmin, BrowserRequest};
use crate::ipc_editor::EditorCall;
use crate::ipc_repo::{RepoRequest, StageOp};
use crate::ipc_session::SessionCall;
use crate::ipc_settings::SettingsCall;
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
    FileTools,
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
            NotForAgents::FileTools => "agents read files and git objects with their own tools",
        }
    }
}

pub fn later_ids() -> Vec<&'static str> {
    [
        projects::LATER,
        sessions::LATER,
        engines::LATER,
        heads::LATER,
        repo::LATER,
        terminal::LATER,
        index::LATER,
        browser::LATER,
        editor::LATER,
        ledger::LATER,
        handoff::LATER,
        compact::LATER,
        settings::LATER,
    ]
    .concat()
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
pub fn exposure(req: &Request) -> Exposure {
    match req {
        Request::Ping
        | Request::Status
        | Request::Publish { .. }
        | Request::Subscribe { .. }
        | Request::Unsubscribe { .. } => Exposure::NotForAgents(NotForAgents::Transport),
        Request::ListProjects => projects::EXPOSE_LIST,
        Request::ListSessions { .. } => sessions::EXPOSE_LIST,
        Request::CreateSession { .. } => sessions::EXPOSE_CREATE,
        Request::OpenProject { .. } => projects::EXPOSE_OPEN,
        Request::UpdateSession { .. } => sessions::EXPOSE_UPDATE,
        Request::DeleteSession { .. } => sessions::EXPOSE_DELETE,
        Request::StartTurn(_) => sessions::EXPOSE_SEND,
        Request::InterruptTurn { .. } => sessions::EXPOSE_INTERRUPT,
        Request::Rewind { .. } => sessions::EXPOSE_REWIND,
        Request::Engines => engines::EXPOSE_ENGINES,
        Request::ReadAgentOptions { .. } => engines::EXPOSE_OPTIONS,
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
            Exposure::Door
        }
        Request::UiHost | Request::UiAnswer { .. } => {
            Exposure::NotForAgents(NotForAgents::WindowHost)
        }
        Request::Session { call } => session_exposure(call),
        Request::Settings { call } => match call {
            SettingsCall::Read { .. } => settings::EXPOSE_READ,
            SettingsCall::Set(_) => settings::EXPOSE_SET,
        },
        Request::Editor {
            call: EditorCall::Open { .. },
        } => editor::EXPOSE_OPEN,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn session_exposure(call: &SessionCall) -> Exposure {
    match call {
        SessionCall::Transcript { .. } => sessions::EXPOSE_TRANSCRIPT,
        SessionCall::Context { .. } => ledger::EXPOSE_CONTEXT,
        SessionCall::Ledger { .. } => ledger::EXPOSE_LEDGER,
        SessionCall::PatchLedger { .. } => ledger::EXPOSE_PATCH,
        SessionCall::Handoff(_) => handoff::EXPOSE_HANDOFF,
        SessionCall::Compact { .. } => compact::EXPOSE_COMPACT,
        SessionCall::Fork { .. } => handoff::EXPOSE_FORK,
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
        | Request::UiAnswer { .. }
        | Request::Session { .. }
        | Request::Settings { .. }
        | Request::Editor { .. } => None,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn repo_exposure(req: &RepoRequest) -> Exposure {
    match req {
        RepoRequest::Blob { .. } => Exposure::NotForAgents(NotForAgents::FileTools),
        RepoRequest::Status { .. } => repo::EXPOSE_STATUS,
        RepoRequest::Diff { .. } => repo::EXPOSE_DIFF,
        RepoRequest::Branches { .. } => repo::EXPOSE_BRANCHES,
        RepoRequest::Stage { mutation, .. } => match mutation {
            StageOp::StageFile { .. } | StageOp::StageHunk { .. } => repo::EXPOSE_STAGE,
            StageOp::UnstageFile { .. } | StageOp::UnstageHunk { .. } => repo::EXPOSE_UNSTAGE,
            StageOp::DiscardFile { .. } | StageOp::DiscardHunk { .. } => repo::EXPOSE_DISCARD,
        },
        RepoRequest::Commit { .. } => repo::EXPOSE_COMMIT,
        RepoRequest::CreateBranch { .. } => repo::EXPOSE_BRANCH_CREATE,
        RepoRequest::SwitchBranch { .. } => repo::EXPOSE_BRANCH_SWITCH,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn index_exposure(call: &IndexCall) -> Exposure {
    match call {
        IndexCall::Status => index::EXPOSE_STATUS,
        IndexCall::Refresh { .. } => index::EXPOSE_REFRESH,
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
        HeadCall::Diff { .. } => heads::EXPOSE_DIFF,
        HeadCall::Open { .. } => Exposure::NotForAgents(NotForAgents::Desktop),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn term_exposure(req: &TermRequest) -> Exposure {
    match req {
        TermRequest::Open { spec } => match spec.command {
            Some(_) => terminal::EXPOSE_RUN,
            None => terminal::EXPOSE_OPEN,
        },
        TermRequest::Close { .. } => terminal::EXPOSE_CLOSE,
        TermRequest::Input { .. } => terminal::EXPOSE_INPUT,
        TermRequest::List { .. } => terminal::EXPOSE_LIST,
        TermRequest::Snapshot { .. } => terminal::EXPOSE_OUTPUT,
        TermRequest::State { .. } => terminal::EXPOSE_STATE,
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
        BrowserRequest::View { .. } => browser::EXPOSE_TABS,
        BrowserRequest::Admin(BrowserAdmin::CloseTab { .. }) => browser::EXPOSE_TAB_CLOSE,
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
                assert!(later_ids().contains(&id), "{id} missing from later_ids()");
            }
            Exposure::NativeTool(name) => assert!(!name.is_empty()),
            Exposure::NotForAgents(why) => assert!(!why.reason().is_empty()),
            Exposure::Door => {}
        }
    }

    #[test]
    fn exposure_names_only_catalogue_or_later_ids() {
        let none = || Exposure::NotForAgents(NotForAgents::Transport);
        check(&Request::Ping, none());
        check(&Request::ListProjects, projects::EXPOSE_LIST);
        check(
            &Request::ListSessions {
                project: ProjectId(1),
            },
            sessions::EXPOSE_LIST,
        );
        check(
            &Request::CreateSession {
                project: ProjectId(1),
            },
            sessions::EXPOSE_CREATE,
        );
        check(
            &Request::OpenProject {
                root: PathBuf::from("p"),
            },
            projects::EXPOSE_OPEN,
        );
        check(&Request::Engines, engines::EXPOSE_ENGINES);
        check(
            &Request::DeleteSession {
                session: SessionId(1),
            },
            sessions::EXPOSE_DELETE,
        );
        check(
            &Request::Repo(RepoRequest::Blob {
                project: ProjectId(1),
                reference: crate::ipc_repo::RepoBlobRef::Head,
                path: "a".into(),
            }),
            Exposure::NotForAgents(NotForAgents::FileTools),
        );
        let term_open = |command: Option<&str>| Request::Term {
            request: TermRequest::Open {
                spec: crate::ipc_term::TermSpec {
                    project: ProjectId(1),
                    cwd: PathBuf::from("p"),
                    kind: crate::ipc_term::TermKind::Shell,
                    size: crate::ipc_term::TermSize { cols: 80, rows: 24 },
                    command: command.map(str::to_owned),
                    opened_by: None,
                },
            },
        };
        check(&term_open(Some("cargo test")), terminal::EXPOSE_RUN);
        check(&term_open(None), terminal::EXPOSE_OPEN);
        let session = |call| Request::Session { call };
        check(
            &session(SessionCall::Transcript {
                session: SessionId(1),
                before: None,
                turns: 3,
                full_turn: None,
            }),
            sessions::EXPOSE_TRANSCRIPT,
        );
        check(
            &session(SessionCall::Context {
                session: SessionId(1),
            }),
            ledger::EXPOSE_CONTEXT,
        );
        check(
            &session(SessionCall::Ledger {
                session: SessionId(1),
            }),
            ledger::EXPOSE_LEDGER,
        );
        check(
            &session(SessionCall::PatchLedger {
                session: SessionId(1),
                rev: None,
                patch: crate::ledger::LedgerPatch::default(),
            }),
            ledger::EXPOSE_PATCH,
        );
        check(
            &session(SessionCall::Handoff(crate::ipc_session::HandoffSpec {
                from: SessionId(1),
                to: None,
                brief: None,
                engine: None,
                agent: None,
                model: None,
                mode: None,
                title: None,
            })),
            handoff::EXPOSE_HANDOFF,
        );
        check(
            &session(SessionCall::Compact {
                session: SessionId(1),
                keep_turns: 2,
                then: None,
            }),
            compact::EXPOSE_COMPACT,
        );
        check(
            &session(SessionCall::Fork {
                session: SessionId(1),
                title: None,
                brief: None,
            }),
            handoff::EXPOSE_FORK,
        );
        check(
            &Request::Settings {
                call: SettingsCall::Read {
                    project: ProjectId(1),
                },
            },
            settings::EXPOSE_READ,
        );
        check(
            &Request::Settings {
                call: SettingsCall::Set(crate::ipc_settings::SettingSet {
                    project: ProjectId(1),
                    layer: crate::ipc_settings::SettingsLayer::Project,
                    key: "dev.command".into(),
                    value: None,
                    rev: None,
                }),
            },
            settings::EXPOSE_SET,
        );
        check(
            &Request::Editor {
                call: EditorCall::Open {
                    project: ProjectId(1),
                    path: "src/lib.rs".into(),
                    line: Some(3),
                },
            },
            editor::EXPOSE_OPEN,
        );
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
            repo::EXPOSE_STATUS,
        );
        check(
            &Request::Repo(RepoRequest::Stage {
                project: ProjectId(1),
                mutation: StageOp::DiscardFile { path: "a".into() },
            }),
            repo::EXPOSE_DISCARD,
        );
        check(
            &Request::Repo(RepoRequest::Commit {
                project: ProjectId(1),
                message: "m".into(),
            }),
            repo::EXPOSE_COMMIT,
        );
        check(
            &Request::Index {
                cap: None,
                call: IndexCall::Refresh {
                    project: ProjectId(1),
                    full: false,
                },
            },
            index::EXPOSE_REFRESH,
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
            heads::EXPOSE_DIFF,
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
            terminal::EXPOSE_CLOSE,
        );
        check(
            &Request::Term {
                request: TermRequest::Snapshot {
                    terminal: TermId(1),
                },
            },
            terminal::EXPOSE_OUTPUT,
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
            browser::EXPOSE_TABS,
        );
        check(
            &browser(BrowserRequest::Admin(BrowserAdmin::CloseTab {
                tab: TabId(1),
            })),
            browser::EXPOSE_TAB_CLOSE,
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
        let later = later_ids();
        assert!(later.len() <= 34, "{}", later.len());
        let mut ids = later.clone();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), later.len(), "later ids must be unique");
        let cat = catalogue();
        for id in &later {
            assert!(
                cat.action(id).is_err() && cat.resource(id).is_err(),
                "{id} is in the catalogue; remove it from its module's LATER"
            );
        }
    }

    #[test]
    fn request_cap_finds_the_turn_capability() {
        let cap = McpCap::try_from("0123456789abcdef0123456789abcdef").ok();
        let act = Request::Act {
            cap: cap.clone(),
            action: sessions::SESSION_CREATE.into(),
            input: serde_json::Value::Null,
        };
        assert_eq!(request_cap(&act), cap.as_ref());
        assert_eq!(request_cap(&Request::ListProjects), None);
        assert_eq!(
            request_cap(&Request::Session {
                call: SessionCall::Ledger {
                    session: SessionId(1)
                },
            }),
            None
        );
    }
}
