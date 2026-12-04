use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::browser::{
    BrowserCall, BrowserError, BrowserInput, BrowserReply, BrowserStep, BrowserTabView,
    BrowserView, Control, ControlCmd, DevicePreset, HttpUrl, TabId,
};
use crate::{ProjectId, SessionId};

/// Browser administration operations. Installation never has a default destination: the user
/// or an agent acting after asking the user must supply one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admin", rename_all = "snake_case")]
pub enum BrowserAdmin {
    /// Plan an install without network or disk writes.
    InstallPlan {
        dest: PathBuf,
    },
    Install {
        dest: PathBuf,
        /// Version the user was shown; must match the pin.
        version: String,
        /// Whether the user explicitly confirmed a system-drive destination.
        c_confirmed: bool,
        /// Agent session the user approved the install for, when the CLI is used by one.
        session: Option<SessionId>,
    },
    SetEnabled {
        project: ProjectId,
        enabled: bool,
    },
    CloseTab {
        tab: TabId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admin_reply", rename_all = "snake_case")]
pub enum BrowserAdminReply {
    Plan {
        version: String,
        url: String,
        size: u64,
        dest: PathBuf,
        /// SHA-256 when pinned.
        sha256: Option<String>,
    },
    Installed {
        version: String,
        binary: PathBuf,
    },
    Ok,
}

/// Viewport pixel size the UI wants screencast frames scaled to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewportHint {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
}

/// One browser request. Agent calls intentionally carry no tab id or session id; the daemon
/// derives both from the turn capability before reaching this request's `AgentCall` arm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_op", rename_all = "snake_case")]
pub enum BrowserRequest {
    /// Daemon-wide install status. This is the `forge browser status` operation.
    Status,
    View {
        project: ProjectId,
    },
    Admin(BrowserAdmin),
    AgentCall {
        call: Box<BrowserCall>,
    },
    Control {
        tab: TabId,
        cmd: ControlCmd,
    },
    /// Forward user input while control is `User`.
    Input {
        tab: TabId,
        input: BrowserInput,
    },
    Navigate {
        tab: TabId,
        url: HttpUrl,
    },
    /// Change device emulation for one tab as a trusted user action.
    SetDevice {
        tab: TabId,
        preset: DevicePreset,
    },
    OpenUserTab {
        project: ProjectId,
        url: Option<HttpUrl>,
    },
    Subscribe {
        tab: TabId,
        hint: ViewportHint,
    },
    Unsubscribe {
        /// Connection-local subscription id assigned by the daemon.
        sub: u64,
    },
    /// Steer the session before its next browser result.
    Steer {
        session: SessionId,
        /// Trusted user text.
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_r", rename_all = "snake_case")]
pub enum BrowserServiceReply {
    Status {
        installed_version: Option<String>,
        binary: Option<PathBuf>,
    },
    View {
        view: BrowserView,
    },
    Admin {
        reply: BrowserAdminReply,
    },
    Call {
        reply: BrowserReply,
    },
    Control {
        control: Control,
    },
    Tab {
        tab: TabId,
    },
    Subscribed {
        sub: u64,
    },
    Ok,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserResponse {
    pub result: Result<BrowserServiceReply, BrowserError>,
}

/// Browser event payload for the durable hub events. Frames never use this type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_event", rename_all = "snake_case")]
pub enum BrowserEvent {
    Tab {
        tab: TabId,
        lifecycle: TabLifecycle,
        /// Last known row. It is still present for `Closed` so late clients can label it.
        row: BrowserTabView,
    },
    Control {
        tab: TabId,
        control: Control,
    },
    Step {
        /// Complete step row; steps are small and are the replay source for a reopened window.
        step: BrowserStep,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabLifecycle {
    Opened,
    /// URL, title, device or another visible row field changed.
    Changed,
    Closed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{BrowserPhase, Ref};

    #[test]
    fn browser_wire_json_snapshot() {
        let url = HttpUrl::new("https://example.com").unwrap_or_else(|err| panic!("{err}"));
        let target = Ref::new("e12").unwrap_or_else(|err| panic!("{err}"));
        let calls = vec![
            BrowserRequest::View {
                project: ProjectId(3),
            },
            BrowserRequest::Admin(BrowserAdmin::InstallPlan {
                dest: PathBuf::from("tools"),
            }),
            BrowserRequest::AgentCall {
                call: Box::new(BrowserCall::Navigate { url: url.clone() }),
            },
            BrowserRequest::AgentCall {
                call: Box::new(BrowserCall::Click { target }),
            },
            BrowserRequest::Control {
                tab: TabId(4),
                cmd: ControlCmd::TakeOver,
            },
            BrowserRequest::OpenUserTab {
                project: ProjectId(3),
                url: Some(url),
            },
        ];
        insta::assert_json_snapshot!("browser_wire_calls", calls);

        let reply = BrowserResponse {
            result: Ok(BrowserServiceReply::View {
                view: BrowserView {
                    phase: BrowserPhase::Running { tabs: 1 },
                    tabs: Vec::new(),
                    steps: Vec::new(),
                    installed_version: Some("158.0.8127.107".into()),
                },
            }),
        };
        insta::assert_json_snapshot!("browser_wire_reply", reply);
    }
}
