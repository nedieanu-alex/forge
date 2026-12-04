//! Agent-browser domain types. These types are pure data and validation; process launching,
//! CDP transport and service policy live outside `forge-core`.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{SessionId, UnixMs};

fn serialize_base64<T, S>(bytes: &T, serializer: S) -> Result<S::Ok, S::Error>
where
    T: AsRef<[u8]> + ?Sized,
    S: Serializer,
{
    use base64::Engine;
    serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes.as_ref()))
}

fn deserialize_base64<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    use base64::Engine;
    let text = String::deserialize(deserializer)?;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "owner", rename_all = "snake_case")]
pub enum TabOwner {
    /// One agent session. The session, not one turn, owns the tab.
    Agent { session: SessionId },
    /// A user tab in the persistent project profile.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Agent,
    /// Agent calls wait while the user decides.
    Paused,
    User,
    /// Browser use was revoked for this session or the tab was stopped.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlCmd {
    Pause,
    Resume,
    TakeOver,
    HandBack,
    /// Revoke browser use. The agent's turn keeps running.
    Stop,
    /// Restart a stopped tab under agent control.
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cannot apply {cmd:?} while browser control is {from:?}")]
pub struct ControlError {
    pub from: Control,
    pub cmd: ControlCmd,
}

impl Control {
    /// The pure control transition table. Effects belong to the browser service.
    pub fn apply(self, cmd: ControlCmd) -> Result<Control, ControlError> {
        let next = match (self, cmd) {
            (Control::Agent, ControlCmd::Pause) => Control::Paused,
            (Control::Paused, ControlCmd::Resume) => Control::Agent,
            (Control::Agent | Control::Paused, ControlCmd::TakeOver) => Control::User,
            (Control::User, ControlCmd::HandBack) => Control::Agent,
            (_, ControlCmd::Stop) => Control::Stopped,
            (Control::Stopped, ControlCmd::Restart) => Control::Agent,
            _ => {
                return Err(ControlError { from: self, cmd });
            }
        };
        Ok(next)
    }

    pub fn initial(owner: TabOwner) -> Control {
        match owner {
            TabOwner::Agent { .. } => Control::Agent,
            TabOwner::User => Control::User,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePreset {
    /// No emulation: the page fills the pane at the screen's own scale (D153).
    Desktop,
    /// Laptop 1280×800 at DPR 2.
    Laptop,
    /// Tablet 820×1180 at DPR 2 with touch.
    Tablet,
    /// Phone 390×844 at DPR 3 with touch and a mobile user agent.
    Phone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSpec {
    /// CSS viewport width.
    pub width: u32,
    /// CSS viewport height.
    pub height: u32,
    pub dpr: u8,
    pub touch: bool,
    pub mobile_ua: bool,
}

impl DevicePreset {
    /// Every preset in toolbar order.
    pub const ALL: [DevicePreset; 4] = [
        DevicePreset::Desktop,
        DevicePreset::Laptop,
        DevicePreset::Tablet,
        DevicePreset::Phone,
    ];

    pub fn spec(self) -> DeviceSpec {
        match self {
            DevicePreset::Desktop => DeviceSpec {
                width: 1440,
                height: 900,
                dpr: 1,
                touch: false,
                mobile_ua: false,
            },
            DevicePreset::Laptop => DeviceSpec {
                width: 1280,
                height: 800,
                dpr: 2,
                touch: false,
                mobile_ua: false,
            },
            DevicePreset::Tablet => DeviceSpec {
                width: 820,
                height: 1180,
                dpr: 2,
                touch: true,
                mobile_ua: false,
            },
            DevicePreset::Phone => DeviceSpec {
                width: 390,
                height: 844,
                dpr: 3,
                touch: true,
                mobile_ua: true,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAccess {
    None,
    /// Observation and navigation, no input or sign-in.
    ReadOnly,
    Full,
}

impl BrowserAccess {
    /// The one access table, used by the service and by the tool list.
    pub fn allows(self, call: &BrowserCall) -> bool {
        match self {
            BrowserAccess::None => false,
            BrowserAccess::Full => true,
            BrowserAccess::ReadOnly => matches!(
                call,
                BrowserCall::Navigate { .. }
                    | BrowserCall::Back
                    | BrowserCall::Snapshot
                    | BrowserCall::WaitFor { .. }
                    | BrowserCall::Assert(_)
                    | BrowserCall::Screenshot { .. }
                    | BrowserCall::Console { .. }
                    | BrowserCall::Network { .. }
                    | BrowserCall::SetDevice { .. }
                    | BrowserCall::Close
            ),
        }
    }

    /// Unprefixed MCP tool names. `browser_sign_in` is never listed here (D122).
    pub fn tool_names(self) -> Vec<&'static str> {
        let read_only = [
            "browser_navigate",
            "browser_back",
            "browser_snapshot",
            "browser_wait_for",
            "browser_assert",
            "browser_screenshot",
            "browser_console",
            "browser_network",
            "browser_set_device",
            "browser_close",
        ];
        match self {
            BrowserAccess::None => Vec::new(),
            BrowserAccess::ReadOnly => read_only.to_vec(),
            BrowserAccess::Full => {
                let mut names = read_only.to_vec();
                names.splice(3..3, ["browser_click", "browser_type", "browser_press_key"]);
                names
            }
        }
    }
}

/// A validated element reference. References are minted by one snapshot generation and are
/// never interpreted as CSS selectors.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Ref(String);

impl Ref {
    /// Validate reference syntax (`e` followed by decimal digits).
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidBrowserInput> {
        let text = text.into();
        let valid = text.len() > 1
            && text.len() <= 32
            && text.starts_with('e')
            && text[1..].bytes().all(|b| b.is_ascii_digit());
        if !valid {
            return Err(InvalidBrowserInput::new(
                "element reference must be e followed by decimal digits",
            ));
        }
        Ok(Ref(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Ref {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::new(text).map_err(serde::de::Error::custom)
    }
}

/// Snapshot-scoped reference table. Navigation and user driving invalidate the whole table.
#[derive(Debug, Clone, Default)]
pub struct RefTable {
    generation: u64,
    live: HashSet<String>,
}

impl RefTable {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Replace the table with references from one new snapshot generation.
    pub fn replace(&mut self, refs: impl IntoIterator<Item = Ref>) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.live = refs.into_iter().map(|r| r.0).collect();
        self.generation
    }

    /// Invalidate every reference after navigation or user input.
    pub fn invalidate(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.live.clear();
    }

    pub fn validate(&self, reference: &Ref) -> Result<(), InvalidBrowserInput> {
        if self.live.contains(reference.as_str()) {
            Ok(())
        } else {
            Err(InvalidBrowserInput::new(
                "element reference is stale or unknown; take a fresh snapshot",
            ))
        }
    }
}

/// A validated top-level HTTP(S) URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct HttpUrl(String);

impl HttpUrl {
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidBrowserInput> {
        let text = text.into();
        let parsed = url::Url::parse(&text)
            .map_err(|err| InvalidBrowserInput::new(format!("invalid URL: {err}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(InvalidBrowserInput::new(
                "browser URLs must be http or https",
            ));
        }
        if parsed.host_str().is_none() {
            return Err(InvalidBrowserInput::new("browser URL must have a host"));
        }
        Ok(HttpUrl(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Remove query and fragment components from URL text. URLs encode both characters when they
/// belong to a path, so the first raw `?` or `#` starts the removable suffix.
pub fn strip_url_query_and_fragment(text: &str) -> String {
    let end = text.find(['?', '#']).unwrap_or(text.len());
    text[..end].to_owned()
}

impl<'de> Deserialize<'de> for HttpUrl {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        Self::new(text).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidBrowserInput(String);

impl InvalidBrowserInput {
    fn new(text: impl Into<String>) -> Self {
        InvalidBrowserInput(text.into())
    }
}

impl Serialize for InvalidBrowserInput {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Key(String);

impl Key {
    /// Validate a non-empty key name without control characters.
    pub fn new(text: impl Into<String>) -> Result<Self, InvalidBrowserInput> {
        let text = text.into();
        if text.is_empty() || text.len() > 64 || text.chars().any(char::is_control) {
            return Err(InvalidBrowserInput::new("invalid key name"));
        }
        Ok(Key(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "wait", content = "value", rename_all = "snake_case")]
pub enum WaitTarget {
    UrlContains(String),
    TitleContains(String),
    /// Page text contains text.
    TextVisible(String),
    Element {
        /// Reference from the current snapshot.
        target: Ref,
        state: ElementState,
    },
    /// No new network or lifecycle activity for a short quiet period.
    Settled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    /// Present in the accessibility tree.
    Exists,
    Visible,
    Enabled,
    /// Absent or hidden.
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "assert", content = "value", rename_all = "snake_case")]
pub enum Assertion {
    UrlContains(String),
    TitleContains(String),
    /// Page text contains text.
    TextVisible(String),
    Element {
        /// Reference from the current snapshot.
        target: Ref,
        state: ElementState,
    },
}

/// One browser action exposed to an agent. No call carries a tab id; the daemon derives the
/// caller's session and therefore the tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_call", rename_all = "snake_case")]
pub enum BrowserCall {
    Navigate {
        url: HttpUrl,
    },
    Back,
    /// Read the compact accessibility snapshot.
    Snapshot,
    Click {
        target: Ref,
    },
    Type {
        target: Ref,
        text: String,
        /// Whether to submit with Enter afterwards.
        submit: bool,
    },
    PressKey {
        key: Key,
    },
    /// Wait for a condition, bounded by the service.
    WaitFor {
        what: WaitTarget,
        /// Timeout in seconds.
        timeout_s: u8,
    },
    Assert(Assertion),
    Screenshot {
        full_page: bool,
    },
    Console {
        /// Only lines after this sequence.
        since: Option<u64>,
    },
    /// Read recent network rows. Headers and bodies are never included.
    Network {
        /// Only rows after this sequence.
        since: Option<u64>,
    },
    SetDevice {
        preset: DevicePreset,
    },
    /// Use a labelled saved sign-in. Values never reach the model.
    SignIn {
        /// User-visible Vault label.
        label: String,
    },
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_reply", rename_all = "snake_case")]
pub enum BrowserReply {
    Text {
        text: String,
        /// Note such as a restart or user-driving notice.
        note: Option<String>,
    },
    Shot {
        png_path: PathBuf,
        /// PNG bytes for clients that can display them. Base64 at the IPC boundary.
        #[serde(
            serialize_with = "serialize_base64",
            deserialize_with = "deserialize_base64"
        )]
        png: Vec<u8>,
    },
    Assert {
        passed: bool,
        actual: String,
    },
}

/// Browser-domain failure callers can act on. Transport failures stay in `IpcError`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
// Adjacent tagging: an internally tagged enum cannot carry `Refused(String)` (D132).
#[serde(tag = "browser_error", content = "detail", rename_all = "snake_case")]
pub enum BrowserError {
    #[error("{0}")]
    Refused(String),
    /// The user paused or took over and the wait budget elapsed.
    #[error("browser control is paused or owned by the user")]
    Paused,
    #[error("browser use was stopped by the user; do not retry, ask them")]
    Stopped,
    #[error("browser backend: {0}")]
    Backend(String),
    #[error("Open Forge to use the browser")]
    NoWindow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTabView {
    pub id: TabId,
    pub owner: TabOwner,
    pub url: String,
    pub title: String,
    pub control: Control,
    pub device: DevicePreset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserView {
    pub phase: BrowserPhase,
    pub tabs: Vec<BrowserTabView>,
    /// Tail of recorded steps.
    pub steps: Vec<BrowserStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserStep {
    /// Per-tab or per-service sequence.
    pub seq: u64,
    pub at_ms: UnixMs,
    pub session: SessionId,
    pub tab: TabId,
    pub tool: String,
    pub what: String,
    pub outcome: StepOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    Ok,
    Failed,
    Info,
    /// User action or steer.
    User,
}

/// Derived browser phase. Never stored as truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum BrowserPhase {
    Ready,
    Starting,
    Running {
        tabs: u32,
    },
    /// Browser crashed. The next action may restart once.
    Crashed {
        message: String,
    },
}

/// JPEG frame bytes. Base64 at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBytes(Vec<u8>);

impl FrameBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        FrameBytes(bytes)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}

impl Serialize for FrameBytes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serialize_base64(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for FrameBytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserialize_base64(deserializer).map(FrameBytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleLine {
    /// Per-tab sequence.
    pub seq: u64,
    pub at_ms: UnixMs,
    pub level: String,
    pub text: String,
}

/// One redacted network row. Headers and bodies are deliberately absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRow {
    /// Per-tab sequence.
    pub seq: u64,
    pub at_ms: UnixMs,
    pub method: String,
    /// URL with known token query parameters masked.
    pub url: String,
    pub status: Option<u16>,
    /// Network failure when the request never received an HTTP status.
    pub error: Option<String>,
    pub kind: String,
    /// Duration in milliseconds when known.
    pub ms: Option<u32>,
    /// Encoded response size when known.
    pub size: Option<u64>,
}

/// Ephemeral or durable browser push. Frames are always ephemeral; lifecycle and control
/// changes are the durable subset chosen by the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "push", rename_all = "snake_case")]
pub enum BrowserPush {
    Page {
        url: String,
        title: String,
        loading: bool,
        can_back: bool,
        control: Control,
        device: DevicePreset,
        /// When the tab session's newest steer text was read, if it was read.
        steer_read_at: Option<UnixMs>,
    },
    /// Newest JPEG screencast frame.
    Frame {
        /// Frame sequence.
        seq: u64,
        /// Pixel width.
        w: u32,
        /// Pixel height.
        h: u32,
        jpeg: FrameBytes,
    },
    Console(ConsoleLine),
    Net(NetworkRow),
    Steer {
        read_at: Option<UnixMs>,
    },
    /// Subscriber fell behind and must resubscribe.
    Dropped,
    OpenView {
        tab: TabId,
        owner: TabOwner,
        profile: PathBuf,
        url: String,
    },
    CloseView {
        tab: TabId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct KeyMods {
    /// Alt/Option.
    pub alt: bool,
    pub ctrl: bool,
    /// Meta/Command/Windows.
    pub meta: bool,
    pub shift: bool,
}

/// Input forwarded only while the user controls the tab. Coordinates are page CSS pixels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "input", rename_all = "snake_case")]
pub enum BrowserInput {
    Move {
        x: i32,
        y: i32,
    },
    Down {
        x: i32,
        y: i32,
        button: MouseButton,
        clicks: u8,
    },
    Up {
        x: i32,
        y: i32,
        button: MouseButton,
    },
    Wheel {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    Key {
        down: bool,
        key: String,
        /// DOM code.
        code: String,
        mods: KeyMods,
        text: Option<String>,
    },
    Text {
        text: String,
    },
}

/// (tool name, step text) for one browser call. The only place step text is written.
pub fn describe(call: &BrowserCall) -> (&'static str, String) {
    match call {
        BrowserCall::Navigate { url } => (
            "browser_navigate",
            format!("Navigate to {}", strip_url_query_and_fragment(url.as_str())),
        ),
        BrowserCall::Back => ("browser_back", "Go back".into()),
        BrowserCall::Snapshot => ("browser_snapshot", "Read page snapshot".into()),
        BrowserCall::Click { target } => ("browser_click", format!("Click [{}]", target.as_str())),
        BrowserCall::Type { target, submit, .. } => {
            let suffix = if *submit { " and submit" } else { "" };
            (
                "browser_type",
                format!("Type into [{}]{suffix}", target.as_str()),
            )
        }
        BrowserCall::PressKey { key } => ("browser_press_key", format!("Press {}", key.as_str())),
        BrowserCall::WaitFor { timeout_s, .. } => {
            ("browser_wait_for", format!("Wait up to {timeout_s}s"))
        }
        BrowserCall::Assert(_) => ("browser_assert", "Assert page state".into()),
        BrowserCall::Screenshot { full_page } => {
            if *full_page {
                ("browser_screenshot", "Capture full-page screenshot".into())
            } else {
                ("browser_screenshot", "Capture screenshot".into())
            }
        }
        BrowserCall::Console { .. } => ("browser_console", "Read console".into()),
        BrowserCall::Network { .. } => ("browser_network", "Read network".into()),
        BrowserCall::SetDevice { preset } => {
            ("browser_set_device", format!("Switch to {preset:?}"))
        }
        BrowserCall::SignIn { label } => ("browser_sign_in", format!("Use saved sign-in {label}")),
        BrowserCall::Close => ("browser_close", "Close the tab".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every browser error and device call must serialize across IPC (D132).
    #[test]
    fn browser_errors_and_device_calls_cross_the_wire() {
        let errors = [
            BrowserError::NoWindow,
            BrowserError::Refused("no".into()),
            BrowserError::Paused,
            BrowserError::Stopped,
            BrowserError::Backend("CDP error".into()),
        ];
        for error in errors {
            let json = serde_json::to_string(&error).expect("serialize error");
            let back: BrowserError = serde_json::from_str(&json).expect("deserialize error");
            assert_eq!(back, error);
        }
        assert_eq!(
            serde_json::to_string(&BrowserError::Paused).expect("serialize"),
            r#"{"browser_error":"paused"}"#,
            "unit errors keep their old wire form"
        );
        let call = BrowserCall::SetDevice {
            preset: DevicePreset::Phone,
        };
        let json = serde_json::to_string(&call).expect("serialize call");
        assert_eq!(
            serde_json::from_str::<BrowserCall>(&json).expect("deserialize call"),
            call
        );
    }

    #[test]
    fn control_transition_table() {
        assert_eq!(Control::Agent.apply(ControlCmd::Pause), Ok(Control::Paused));
        assert_eq!(
            Control::Paused.apply(ControlCmd::Resume),
            Ok(Control::Agent)
        );
        assert_eq!(
            Control::Agent.apply(ControlCmd::TakeOver),
            Ok(Control::User)
        );
        assert_eq!(
            Control::Paused.apply(ControlCmd::TakeOver),
            Ok(Control::User)
        );
        assert_eq!(
            Control::User.apply(ControlCmd::HandBack),
            Ok(Control::Agent)
        );
        for control in [
            Control::Agent,
            Control::Paused,
            Control::User,
            Control::Stopped,
        ] {
            assert_eq!(control.apply(ControlCmd::Stop), Ok(Control::Stopped));
        }
        assert_eq!(
            Control::Stopped.apply(ControlCmd::Restart),
            Ok(Control::Agent)
        );
        assert!(Control::Agent.apply(ControlCmd::Resume).is_err());
        assert!(Control::User.apply(ControlCmd::Pause).is_err());
    }

    #[test]
    fn browser_input_text_roundtrips_through_json() {
        let input = BrowserInput::Text {
            text: "hello".into(),
        };
        let json = serde_json::to_string(&input).expect("serialize text input");
        let back: BrowserInput = serde_json::from_str(&json).expect("deserialize text input");
        assert_eq!(back, input);
    }

    #[test]
    fn shot_png_serializes_as_base64() {
        let reply = BrowserReply::Shot {
            png_path: std::path::PathBuf::from("shot.png"),
            png: b"png-bytes".to_vec(),
        };
        let value = serde_json::to_value(&reply).expect("serialize shot");
        assert_eq!(
            value["png"],
            serde_json::Value::String("cG5nLWJ5dGVz".into()),
            "PNG bytes must not serialize as a JSON number array"
        );
        let back: BrowserReply = serde_json::from_value(value).expect("deserialize shot");
        assert_eq!(back, reply);
    }

    #[test]
    fn device_presets_match_plan() {
        assert_eq!(
            DevicePreset::Desktop.spec(),
            DeviceSpec {
                width: 1440,
                height: 900,
                dpr: 1,
                touch: false,
                mobile_ua: false,
            }
        );
        assert_eq!(
            DevicePreset::Laptop.spec(),
            DeviceSpec {
                width: 1280,
                height: 800,
                dpr: 2,
                touch: false,
                mobile_ua: false,
            }
        );
        assert_eq!(
            DevicePreset::Tablet.spec(),
            DeviceSpec {
                width: 820,
                height: 1180,
                dpr: 2,
                touch: true,
                mobile_ua: false,
            }
        );
        assert_eq!(
            DevicePreset::Phone.spec(),
            DeviceSpec {
                width: 390,
                height: 844,
                dpr: 3,
                touch: true,
                mobile_ua: true,
            }
        );
    }

    #[test]
    fn url_policy_table() {
        assert!(HttpUrl::new("https://example.com").is_ok());
        assert!(HttpUrl::new("http://127.0.0.1:8000/x").is_ok());
        for bad in [
            "file:///tmp/x",
            "chrome://settings",
            "devtools://x",
            "view-source:https://example.com",
            "javascript:alert(1)",
            "data:text/html,x",
        ] {
            assert!(HttpUrl::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ref_is_only_valid_for_its_generation() {
        let mut table = RefTable::default();
        let first = Ref::new("e12").unwrap_or_else(|err| panic!("{err}"));
        table.replace([first.clone()]);
        assert!(table.validate(&first).is_ok());
        table.invalidate();
        assert!(table.validate(&first).is_err());
        table.replace([Ref::new("e13").unwrap_or_else(|err| panic!("{err}"))]);
        assert!(table.validate(&first).is_err());
    }

    #[test]
    fn readonly_access_table() {
        let url = HttpUrl::new("https://example.com").unwrap_or_else(|err| panic!("{err}"));
        assert!(BrowserAccess::ReadOnly.allows(&BrowserCall::Navigate { url }));
        assert!(BrowserAccess::ReadOnly.allows(&BrowserCall::Snapshot));
        let target = Ref::new("e1").unwrap_or_else(|err| panic!("{err}"));
        assert!(!BrowserAccess::ReadOnly.allows(&BrowserCall::Click { target }));
        assert!(!BrowserAccess::None.allows(&BrowserCall::Snapshot));
        assert!(BrowserAccess::ReadOnly.allows(&BrowserCall::Close));
        assert!(!BrowserAccess::None.allows(&BrowserCall::Close));
        for access in [BrowserAccess::ReadOnly, BrowserAccess::Full] {
            assert!(access.tool_names().contains(&"browser_close"), "{access:?}");
        }
        assert!(BrowserAccess::Full.allows(&BrowserCall::SignIn {
            label: "example".into(),
        }));
    }
}
