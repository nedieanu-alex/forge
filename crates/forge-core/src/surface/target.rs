use crate::browser::TabId;
use crate::hydra::{HeadCall, HeadId};
use crate::index::IndexCall;
use crate::ipc::Request;
use crate::ipc_browser::{BrowserAdmin, BrowserRequest};
use crate::ipc_editor::EditorCall;
use crate::ipc_repo::RepoRequest;
use crate::ipc_session::SessionCall;
use crate::ipc_settings::SettingsCall;
use crate::ipc_term::{TermId, TermRequest};
use crate::{ProjectId, SessionId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    None,
    Project(ProjectId),
    NewProject,
    Session(SessionId),
    Terminal(TermId),
    Head {
        lead: Option<SessionId>,
        head: HeadId,
    },
    Tab(TabId),
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
pub fn request_target(req: &Request) -> Target {
    match req {
        Request::Ping
        | Request::Status
        | Request::Publish { .. }
        | Request::Subscribe { .. }
        | Request::Unsubscribe { .. }
        | Request::ListProjects
        | Request::Engines
        | Request::SetModelUpdates { .. }
        | Request::AddAgent { .. }
        | Request::RemoveAgent { .. }
        | Request::InterruptTurn { .. }
        | Request::Shutdown
        | Request::Act { .. }
        | Request::Read { .. }
        | Request::Wait { .. }
        | Request::Ui { .. }
        | Request::UiHost
        | Request::UiAnswer { .. } => Target::None,
        Request::OpenProject { .. } => Target::NewProject,
        Request::ListSessions { project } | Request::CreateSession { project } => {
            Target::Project(*project)
        }
        Request::ReadAgentOptions { project, .. } => project.map_or(Target::None, Target::Project),
        Request::UpdateSession { session, .. }
        | Request::DeleteSession { session }
        | Request::Rewind { session, .. } => Target::Session(*session),
        Request::StartTurn(start) => Target::Session(start.session),
        Request::Repo(repo) => Target::Project(repo_project(repo)),
        Request::Index { call, .. } => index_target(call),
        Request::Heads { lead, call, .. } => head_target(*lead, call),
        Request::Term { request } => term_target(request),
        Request::Browser { request, .. } => browser_target(request),
        Request::Session { call } => Target::Session(session_call_target(call)),
        Request::Settings { call } => Target::Project(match call {
            SettingsCall::Read { project } => *project,
            SettingsCall::Set(set) => set.project,
        }),
        Request::Editor {
            call: EditorCall::Open { project, .. },
        } => Target::Project(*project),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn repo_project(req: &RepoRequest) -> ProjectId {
    match req {
        RepoRequest::Blob { project, .. }
        | RepoRequest::Status { project }
        | RepoRequest::Diff { project, .. }
        | RepoRequest::Stage { project, .. }
        | RepoRequest::Commit { project, .. }
        | RepoRequest::Branches { project }
        | RepoRequest::CreateBranch { project, .. }
        | RepoRequest::SwitchBranch { project, .. } => *project,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn index_target(call: &IndexCall) -> Target {
    match call {
        IndexCall::Refresh { project, .. } => Target::Project(*project),
        IndexCall::Status
        | IndexCall::SetAuto { .. }
        | IndexCall::InstallPlan { .. }
        | IndexCall::Install { .. }
        | IndexCall::Explore { .. } => Target::None,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn head_target(lead: Option<SessionId>, call: &HeadCall) -> Target {
    match call {
        HeadCall::Send { head, .. }
        | HeadCall::Interrupt { head }
        | HeadCall::Close { head, .. }
        | HeadCall::Merge { head }
        | HeadCall::Diff { head }
        | HeadCall::Open { head } => Target::Head { lead, head: *head },
        HeadCall::Create(_) | HeadCall::Wait(_) | HeadCall::List => {
            lead.map_or(Target::None, Target::Session)
        }
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn term_target(req: &TermRequest) -> Target {
    match req {
        TermRequest::Open { spec } => Target::Project(spec.project),
        TermRequest::List { project } => Target::Project(*project),
        TermRequest::Close { terminal }
        | TermRequest::Input { terminal, .. }
        | TermRequest::Resize { terminal, .. }
        | TermRequest::Subscribe { terminal }
        | TermRequest::Snapshot { terminal }
        | TermRequest::State { terminal } => Target::Terminal(*terminal),
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn browser_target(req: &BrowserRequest) -> Target {
    match req {
        BrowserRequest::View { project }
        | BrowserRequest::OpenUserTab { project, .. }
        | BrowserRequest::Admin(BrowserAdmin::SetEnabled { project, .. }) => {
            Target::Project(*project)
        }
        BrowserRequest::Admin(BrowserAdmin::CloseTab { tab })
        | BrowserRequest::Control { tab, .. }
        | BrowserRequest::Input { tab, .. }
        | BrowserRequest::Navigate { tab, .. }
        | BrowserRequest::History { tab, .. }
        | BrowserRequest::SetDevice { tab, .. }
        | BrowserRequest::Subscribe { tab, .. }
        | BrowserRequest::ViewFailed { tab, .. }
        | BrowserRequest::Still { tab } => Target::Tab(*tab),
        BrowserRequest::Steer { session, .. } => Target::Session(*session),
        BrowserRequest::AgentCall { .. }
        | BrowserRequest::Unsubscribe { .. }
        | BrowserRequest::HostViews => Target::None,
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
fn session_call_target(call: &SessionCall) -> SessionId {
    match call {
        SessionCall::Transcript { session, .. }
        | SessionCall::Context { session }
        | SessionCall::Ledger { session }
        | SessionCall::PatchLedger { session, .. }
        | SessionCall::Compact { session, .. }
        | SessionCall::Fork { session, .. } => *session,
        SessionCall::Handoff(spec) => spec.from,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::ipc_session::HandoffSpec;
    use crate::ipc_settings::{SettingSet, SettingsLayer};
    use crate::ipc_term::{TermKind, TermSize, TermSpec};
    use crate::ledger::LedgerPatch;

    #[test]
    fn request_target_covers_new_variants() {
        let session = |call| request_target(&Request::Session { call });
        let s7 = Target::Session(SessionId(7));
        assert_eq!(
            session(SessionCall::Transcript {
                session: SessionId(7),
                before: None,
                turns: 3,
                full_turn: None,
            }),
            s7
        );
        assert_eq!(
            session(SessionCall::Context {
                session: SessionId(7)
            }),
            s7
        );
        assert_eq!(
            session(SessionCall::Ledger {
                session: SessionId(7)
            }),
            s7
        );
        assert_eq!(
            session(SessionCall::PatchLedger {
                session: SessionId(7),
                rev: None,
                patch: LedgerPatch::default(),
            }),
            s7
        );
        assert_eq!(
            session(SessionCall::Handoff(HandoffSpec {
                from: SessionId(7),
                to: Some(SessionId(9)),
                brief: None,
                engine: None,
                agent: None,
                model: None,
                mode: None,
                title: None,
            })),
            s7
        );
        assert_eq!(
            session(SessionCall::Compact {
                session: SessionId(7),
                keep_turns: 1,
                then: None,
            }),
            s7
        );
        assert_eq!(
            session(SessionCall::Fork {
                session: SessionId(7),
                title: None,
                brief: None,
            }),
            s7
        );

        let p3 = Target::Project(ProjectId(3));
        assert_eq!(
            request_target(&Request::Settings {
                call: SettingsCall::Read {
                    project: ProjectId(3)
                },
            }),
            p3
        );
        assert_eq!(
            request_target(&Request::Settings {
                call: SettingsCall::Set(SettingSet {
                    project: ProjectId(3),
                    layer: SettingsLayer::App,
                    key: "dev.command".into(),
                    value: None,
                    rev: None,
                }),
            }),
            p3
        );
        assert_eq!(
            request_target(&Request::Editor {
                call: EditorCall::Open {
                    project: ProjectId(3),
                    path: "src/lib.rs".into(),
                    line: Some(4),
                },
            }),
            p3
        );
    }

    #[test]
    fn request_target_names_what_the_door_must_check() {
        assert_eq!(
            request_target(&Request::OpenProject {
                root: PathBuf::from("p")
            }),
            Target::NewProject
        );
        assert_eq!(
            request_target(&Request::Term {
                request: TermRequest::Input {
                    terminal: TermId(4),
                    data: crate::ipc_term::TermBytes::new(b"ls\r".to_vec()),
                },
            }),
            Target::Terminal(TermId(4))
        );
        assert_eq!(
            request_target(&Request::Term {
                request: TermRequest::Open {
                    spec: TermSpec {
                        project: ProjectId(3),
                        cwd: PathBuf::from("p"),
                        kind: TermKind::Task,
                        size: TermSize {
                            cols: 120,
                            rows: 40
                        },
                        command: Some("cargo test".into()),
                        opened_by: Some(SessionId(7)),
                    },
                },
            }),
            Target::Project(ProjectId(3))
        );
        assert_eq!(
            request_target(&Request::Heads {
                cap: None,
                lead: Some(SessionId(7)),
                call: HeadCall::Diff { head: HeadId(2) },
            }),
            Target::Head {
                lead: Some(SessionId(7)),
                head: HeadId(2)
            }
        );
        assert_eq!(
            request_target(&Request::Browser {
                cap: None,
                request: BrowserRequest::Admin(BrowserAdmin::CloseTab { tab: TabId(5) }),
            }),
            Target::Tab(TabId(5))
        );
        assert_eq!(
            request_target(&Request::DeleteSession {
                session: SessionId(7)
            }),
            Target::Session(SessionId(7))
        );
        assert_eq!(request_target(&Request::ListProjects), Target::None);
    }
}
