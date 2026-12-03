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

/// Id of one browser tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

/// Who owns a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "owner", rename_all = "snake_case")]
pub enum TabOwner {
    /// One agent session. The session, not one turn, owns the tab.
    Agent {
        /// Owning session.
        session: SessionId,
    },
    /// A user tab in the persistent project profile.
    User,
}

/// Browser control state for one tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// The agent may drive.
    Agent,
    /// Agent calls wait while the user decides.
    Paused,
    /// The user is driving.
    User,
    /// Browser use was revoked for this session or the tab was stopped.
    Stopped,
}

/// User control command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlCmd {
    /// Pause before the next agent browser action.
    Pause,
    /// Let the agent continue.
    Resume,
    /// Give the user control.
    TakeOver,
    /// Return control to the agent.
    HandBack,
    /// Revoke browser use. The agent's turn keeps running.
    Stop,
    /// Restart a stopped tab under agent control.
    Restart,
}

/// Invalid control transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("cannot apply {cmd:?} while browser control is {from:?}")]
pub struct ControlError {
    /// State before the command.
    pub from: Control,
    /// Rejected command.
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

    /// Control state for a newly opened tab.
    pub fn initial(owner: TabOwner) -> Control {
        match owner {
            TabOwner::Agent { .. } => Control::Agent,
            TabOwner::User => Control::User,
        }
    }
}

/// Device presets shown in the browser toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevicePreset {
    /// Desktop 1440×900 at DPR 1.
    Desktop,
    /// Laptop 1280×800 at DPR 2.
    Laptop,
    /// Tablet 820×1180 at DPR 2 with touch.
    Tablet,
    /// Phone 390×844 at DPR 3 with touch and a mobile user agent.
    Phone,
}

/// Concrete emulation values of one preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSpec {
    /// CSS viewport width.
    pub width: u32,
    /// CSS viewport height.
    pub height: u32,
    /// Device scale factor.
    pub dpr: u8,
    /// Whether touch emulation is enabled.
    pub touch: bool,
    /// Whether the browser uses a mobile user agent.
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

    /// The preset's emulation values.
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

/// How much browser access a turn has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAccess {
    /// No browser tools.
    None,
    /// Observation and navigation, no input or sign-in.
    ReadOnly,
    /// Full browser control.
    Full,
}

impl BrowserAccess {
    /// Whether this access permits one call. This is the single access table used by the
    /// service and by the tool list.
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
                    | BrowserCall::SetDevice(_)
            ),
        }
    }

    /// Unprefixed MCP tool names available at this access level. `browser_sign_in` is not
    /// listed here because the only provider in this milestone is `NoSignIns`; a provider
    /// with labels can add it without changing the access table.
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

    /// Reference text.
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
    /// Current generation.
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

    /// Validate that a reference belongs to the current generation.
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
    /// Parse and validate a URL at the input boundary. Only HTTP and HTTPS are accepted.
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

    /// URL text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Remove query and fragment components from URL text. URLs encode both characters when they
/// belong to a path, so the first raw `?` or `#` starts the removable suffix.
pub fn strip_url_query_and_fragment(text: &str) -> String {
    let end = text.find(|ch| ch == '?' || ch == '#').unwrap_or(text.len());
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

/// Validation failure for browser input newtypes.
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

/// Key input for `PressKey`.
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

    /// Key text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a wait call waits for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "wait", content = "value", rename_all = "snake_case")]
pub enum WaitTarget {
    /// URL contains text.
    UrlContains(String),
    /// Title contains text.
    TitleContains(String),
    /// Page text contains text.
    TextVisible(String),
    /// Snapshot reference reaches a state.
    Element {
        /// Reference from the current snapshot.
        target: Ref,
        /// Required state.
        state: ElementState,
    },
    /// No new network or lifecycle activity for a short quiet period.
    Settled,
}

/// Observable element state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    /// Present in the accessibility tree.
    Exists,
    /// Visible to the user.
    Visible,
    /// Enabled for input.
    Enabled,
    /// Absent or hidden.
    Hidden,
}

/// Assertion evaluated by the browser service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "assert", content = "value", rename_all = "snake_case")]
pub enum Assertion {
    /// URL contains text.
    UrlContains(String),
    /// Title contains text.
    TitleContains(String),
    /// Page text contains text.
    TextVisible(String),
    /// Element reaches a state.
    Element {
        /// Reference from the current snapshot.
        target: Ref,
        /// Required state.
        state: ElementState,
    },
}

/// One browser action exposed to an agent. No call carries a tab id; the daemon derives the
/// caller's session and therefore the tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_call", rename_all = "snake_case")]
pub enum BrowserCall {
    /// Navigate the session tab.
    Navigate {
        /// Top-level HTTP(S) URL.
        url: HttpUrl,
    },
    /// Go back.
    Back,
    /// Read the compact accessibility snapshot.
    Snapshot,
    /// Click a snapshot reference.
    Click {
        /// Target reference.
        target: Ref,
    },
    /// Type into a snapshot reference.
    Type {
        /// Target reference.
        target: Ref,
        /// Text to insert.
        text: String,
        /// Whether to submit with Enter afterwards.
        submit: bool,
    },
    /// Press one key.
    PressKey {
        /// Key name.
        key: Key,
    },
    /// Wait for a condition, bounded by the service.
    WaitFor {
        /// Condition.
        what: WaitTarget,
        /// Timeout in seconds.
        timeout_s: u8,
    },
    /// Assert page state.
    Assert(Assertion),
    /// Capture a screenshot on request.
    Screenshot {
        /// Capture the full page rather than the viewport.
        full_page: bool,
    },
    /// Read recent console lines.
    Console {
        /// Only lines after this sequence.
        since: Option<u64>,
    },
    /// Read recent network rows. Headers and bodies are never included.
    Network {
        /// Only rows after this sequence.
        since: Option<u64>,
    },
    /// Change device emulation.
    SetDevice(DevicePreset),
    /// Use a labelled saved sign-in. Values never reach the model.
    SignIn {
        /// User-visible Vault label.
        label: String,
    },
}

/// Browser action reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "browser_reply", rename_all = "snake_case")]
pub enum BrowserReply {
    /// Text result with an optional user/control note.
    Text {
        /// Result text.
        text: String,
        /// Note such as a restart or user-driving notice.
        note: Option<String>,
    },
    /// Screenshot bytes and the path where they were written.
    Shot {
        /// PNG file path.
        png_path: PathBuf,
        /// PNG bytes for clients that can display them. Base64 at the IPC boundary.
        #[serde(
            serialize_with = "serialize_base64",
            deserialize_with = "deserialize_base64"
        )]
        png: Vec<u8>,
    },
    /// Assertion result.
    Assert {
        /// Whether it passed.
        passed: bool,
        /// Observed value.
        actual: String,
    },
}

/// Browser-domain failure callers can act on. Transport failures stay in `IpcError`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "browser_error", rename_all = "snake_case")]
pub enum BrowserError {
    /// Chrome for Testing is not installed.
    #[error(
        "Chrome for Testing is not installed. Ask the user where to install it, then run `forge browser install --dest <dir>`, or tell them to press Install in the Agent browser panel."
    )]
    NotInstalled,
    /// Validation or policy refused the call.
    #[error("{0}")]
    Refused(String),
    /// The user paused or took over and the wait budget elapsed.
    #[error("browser control is paused or owned by the user")]
    Paused,
    /// The user stopped browser use for this session.
    #[error("browser use was stopped by the user; do not retry, ask them")]
    Stopped,
    /// Browser or CDP backend failure.
    #[error("browser backend: {0}")]
    Backend(String),
}

/// One tab row in the browser view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserTabView {
    /// Tab id.
    pub id: TabId,
    /// Owner.
    pub owner: TabOwner,
    /// Current URL.
    pub url: String,
    /// Page title.
    pub title: String,
    /// Control state.
    pub control: Control,
    /// Device preset.
    pub device: DevicePreset,
}

/// Snapshot of browser state for the UI and CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserView {
    /// Derived phase.
    pub phase: BrowserPhase,
    /// Open tabs.
    pub tabs: Vec<BrowserTabView>,
    /// Tail of recorded steps.
    pub steps: Vec<BrowserStep>,
    /// Installed Chrome version when known.
    pub installed_version: Option<String>,
}

/// One recorded browser step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserStep {
    /// Per-tab or per-service sequence.
    pub seq: u64,
    /// Unix milliseconds.
    pub at_ms: UnixMs,
    /// Acting session.
    pub session: SessionId,
    /// Tab acted on.
    pub tab: TabId,
    /// Tool name.
    pub tool: String,
    /// Short human-readable action.
    pub what: String,
    /// Outcome shown in the step list.
    pub outcome: StepOutcome,
}

/// Step outcome colour and meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    /// Completed.
    Ok,
    /// Failed.
    Failed,
    /// Informational.
    Info,
    /// User action or steer.
    User,
}

/// Derived browser phase. Never stored as truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum BrowserPhase {
    /// Chrome for Testing is not installed.
    NotInstalled,
    /// Install is running.
    Installing {
        /// Percent complete when known.
        pct: u8,
    },
    /// Installed but not running.
    Ready,
    /// Process is starting.
    Starting,
    /// Browser host is running.
    Running {
        /// Open tab count.
        tabs: u32,
    },
    /// Browser crashed. The next action may restart once.
    Crashed {
        /// Short failure.
        message: String,
    },
}

/// JPEG frame bytes. Base64 at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBytes(Vec<u8>);

impl FrameBytes {
    /// Wrap bytes.
    pub fn new(bytes: Vec<u8>) -> Self {
        FrameBytes(bytes)
    }

    /// Borrow bytes.
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    /// Unwrap bytes.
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

/// One console line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleLine {
    /// Per-tab sequence.
    pub seq: u64,
    /// Unix milliseconds.
    pub at_ms: UnixMs,
    /// Console level.
    pub level: String,
    /// Line text.
    pub text: String,
}

/// One redacted network row. Headers and bodies are deliberately absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkRow {
    /// Per-tab sequence.
    pub seq: u64,
    /// Unix milliseconds.
    pub at_ms: UnixMs,
    /// HTTP method.
    pub method: String,
    /// URL with known token query parameters masked.
    pub url: String,
    /// HTTP status when known.
    pub status: Option<u16>,
    /// Network failure when the request never received an HTTP status.
    pub error: Option<String>,
    /// Resource type.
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
    /// Page state.
    Page {
        /// Current URL.
        url: String,
        /// Page title.
        title: String,
        /// Whether navigation is loading.
        loading: bool,
        /// Whether Back is available.
        can_back: bool,
        /// Control state.
        control: Control,
        /// Device preset.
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
        /// JPEG bytes.
        jpeg: FrameBytes,
    },
    /// Console line.
    Console(ConsoleLine),
    /// Network row.
    Net(NetworkRow),
    /// Steer read state.
    Steer {
        /// When the steer text was read, unix milliseconds.
        read_at: Option<UnixMs>,
    },
    /// Subscriber fell behind and must resubscribe.
    Dropped,
}

/// Mouse button for browser input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    /// Left button.
    Left,
    /// Middle button.
    Middle,
    /// Right button.
    Right,
}

/// Keyboard modifier bitset in one portable shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct KeyMods {
    /// Alt/Option.
    pub alt: bool,
    /// Control.
    pub ctrl: bool,
    /// Meta/Command/Windows.
    pub meta: bool,
    /// Shift.
    pub shift: bool,
}

/// Input forwarded only while the user controls the tab. Coordinates are page CSS pixels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "input", rename_all = "snake_case")]
pub enum BrowserInput {
    /// Mouse move.
    Move {
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
    },
    /// Mouse down.
    Down {
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Button.
        button: MouseButton,
        /// Click count.
        clicks: u8,
    },
    /// Mouse up.
    Up {
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Button.
        button: MouseButton,
    },
    /// Mouse wheel.
    Wheel {
        /// X coordinate.
        x: i32,
        /// Y coordinate.
        y: i32,
        /// Horizontal delta.
        dx: i32,
        /// Vertical delta.
        dy: i32,
    },
    /// Key event.
    Key {
        /// Whether this is key-down.
        down: bool,
        /// Key name.
        key: String,
        /// DOM code.
        code: String,
        /// Modifiers.
        mods: KeyMods,
        /// Text produced by the key, when any.
        text: Option<String>,
    },
    /// Insert text directly.
    Text {
        /// Text to insert.
        text: String,
    },
}

/// Produce the single human-readable step description for one browser call. The service uses
/// this rather than hand-writing step text at each call site.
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
        BrowserCall::SetDevice(device) => ("browser_set_device", format!("Switch to {device:?}")),
        BrowserCall::SignIn { label } => ("browser_sign_in", format!("Use saved sign-in {label}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(BrowserAccess::Full.allows(&BrowserCall::SignIn {
            label: "example".into(),
        }));
    }
}
