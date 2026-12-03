//! Browser IPC envelope. Domain types live in `crate::browser`; this module keeps the wire
//! operations and the fallible reply envelope in one place.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::browser::{
    BrowserCall, BrowserError, BrowserInput, BrowserReply, BrowserView, Control, ControlCmd,
    HttpUrl, TabId,
};
use crate::{ProjectId, SessionId, UnixMs};

/// Browser administration operations. Installation never has a default destination: the user
/// or an agent acting after asking the user must supply one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admin", rename_all = "snake_case")]
pub enum BrowserAdmin {
    /// Plan an install without network or disk writes.
    InstallPlan {
        /// User-chosen install parent folder.
        dest: PathBuf,
    },
    /// Install the pinned browser.
    Install {
        /// User-chosen install parent folder.
        dest: PathBuf,
        /// Version the user was shown; must match the pin.
        version: String,
        /// Whether the user explicitly confirmed a system-drive destination.
        c_confirmed: bool,
    },
    /// Turn browser tools on or off for a project.
    SetEnabled {
        /// Project.
        project: ProjectId,
        /// New enabled state.
        enabled: bool,
    },
    /// Close one tab.
    CloseTab {
        /// Tab to close.
        tab: TabId,
    },
}

/// Successful administration reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "admin_reply", rename_all = "snake_case")]
pub enum BrowserAdminReply {
    /// Install plan.
    Plan {
        /// Exact pinned version.
        version: String,
        /// Download URL.
        url: String,
        /// Compressed size in bytes.
        size: u64,
        /// Chosen destination.
        dest: PathBuf,
        /// SHA-256 when pinned. Chrome for Testing currently ships with none.
        sha256: Option<String>,
    },
    /// Install completed.
    Installed {
        /// Installed version.
        version: String,
        /// Browser executable.
        binary: PathBuf,
    },
    /// Mutation accepted.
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
    /// Read the derived browser view for one project.
    View {
        /// Project.
        project: ProjectId,
    },
    /// Administration operation.
    Admin(BrowserAdmin),
    /// One agent browser call.
    AgentCall {
        /// Project the session belongs to, checked against the capability by the daemon.
        project: ProjectId,
        /// Browser call.
        call: Box<BrowserCall>,
    },
    /// User control command for one tab.
    Control {
        /// Tab.
        tab: TabId,
        /// Command.
        cmd: ControlCmd,
    },
    /// Forward user input while control is `User`.
    Input {
        /// Tab.
        tab: TabId,
        /// Input event.
        input: BrowserInput,
    },
    /// Open a persistent user tab.
    OpenUserTab {
        /// Project.
        project: ProjectId,
        /// Initial URL.
        url: Option<HttpUrl>,
    },
    /// Subscribe to page state and ephemeral frames.
    Subscribe {
        /// Tab.
        tab: TabId,
        /// Desired frame size.
        hint: ViewportHint,
    },
    /// Stop a browser subscription.
    Unsubscribe {
        /// Connection-local subscription id assigned by the daemon.
        sub: u64,
    },
    /// Steer the session before its next browser result.
    Steer {
        /// Session to steer.
        session: SessionId,
        /// Trusted user text.
        text: String,
    },
}

/// Successful browser-service reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_r", rename_all = "snake_case")]
pub enum BrowserServiceReply {
    /// Derived view.
    View {
        /// Browser view.
        view: BrowserView,
    },
    /// Administration result.
    Admin {
        /// Administration reply.
        reply: BrowserAdminReply,
    },
    /// Agent call result.
    Call {
        /// Browser reply.
        reply: BrowserReply,
    },
    /// New control state.
    Control {
        /// Control after the transition.
        control: Control,
    },
    /// Opened tab.
    Tab {
        /// Tab id.
        tab: TabId,
    },
    /// Subscription started.
    Subscribed {
        /// Connection-local subscription id.
        sub: u64,
    },
    /// Mutation accepted.
    Ok,
}

/// Reply payload for every browser request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserResponse {
    /// Domain result.
    pub result: Result<BrowserServiceReply, BrowserError>,
}

/// Browser event payload for the durable hub events. Frames never use this type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_event", rename_all = "snake_case")]
pub enum BrowserEvent {
    /// Tab opened or changed.
    Tab {
        /// Tab.
        tab: TabId,
        /// Current URL.
        url: String,
        /// Page title.
        title: String,
    },
    /// Control changed.
    Control {
        /// Tab.
        tab: TabId,
        /// New control state.
        control: Control,
    },
    /// Step recorded.
    Step {
        /// Step sequence.
        seq: u64,
        /// Unix milliseconds.
        at_ms: UnixMs,
        /// Human-readable action.
        what: String,
    },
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
                project: ProjectId(3),
                call: Box::new(BrowserCall::Navigate { url: url.clone() }),
            },
            BrowserRequest::AgentCall {
                project: ProjectId(3),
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
