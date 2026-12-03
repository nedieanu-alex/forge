//! Terminal IPC types. PTY bytes are base64 strings at the wire boundary and typed bytes inside.

use std::path::PathBuf;

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ProjectId;

/// Daemon-chosen terminal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TermId(pub u64);

/// Why a terminal exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermKind {
    /// Interactive user shell.
    Shell,
    /// Forge-managed development server.
    DevServer,
    /// One command such as a test run.
    Task,
}

/// Terminal size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
}

impl TermSize {
    /// A size after validating wire input.
    pub fn new(cols: u16, rows: u16) -> Result<Self, String> {
        if cols == 0 || rows == 0 || cols > 500 || rows > 500 {
            return Err("terminal size must be within 1..=500 rows and columns".into());
        }
        Ok(Self { cols, rows })
    }
}

/// What to open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSpec {
    /// Owning project.
    pub project: ProjectId,
    /// Shell or task working folder, normally the project root.
    pub cwd: PathBuf,
    /// Terminal purpose.
    pub kind: TermKind,
    /// Initial size.
    pub size: TermSize,
    /// A command line to run through the shell. `None` opens an interactive shell.
    pub command: Option<String>,
}

/// Terminal exit state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermExit {
    /// Exit code when the OS reports one.
    pub code: Option<u32>,
    /// Signal name on Unix.
    pub signal: Option<String>,
}

/// Information the UI lists or uses for a quit warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermInfo {
    /// Terminal id.
    pub id: TermId,
    /// Owning project.
    pub project: ProjectId,
    /// Purpose.
    pub kind: TermKind,
    /// Working folder.
    pub cwd: PathBuf,
    /// Shell program.
    pub shell: PathBuf,
    /// Current size.
    pub size: TermSize,
    /// Whether a foreground or child command is running.
    pub running: bool,
    /// Exit state after the shell process exits.
    pub exit: Option<TermExit>,
}

/// A byte chunk encoded once at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermBytes(Vec<u8>);

impl TermBytes {
    /// Wrap bytes.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Borrow the bytes.
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    /// Unwrap the bytes.
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }

    /// Encoded length on the wire.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for TermBytes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for TermBytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(serde::de::Error::custom)?;
        Ok(Self(bytes))
    }
}

/// Terminal requests. Byte input is base64 at the wire boundary through [`TermBytes`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TermRequest {
    /// Open a terminal.
    Open {
        /// What to open.
        spec: TermSpec,
    },
    /// Close a terminal and kill its process tree.
    Close {
        /// Terminal id.
        terminal: TermId,
    },
    /// List one project's terminals.
    List {
        /// Project.
        project: ProjectId,
    },
    /// Write input bytes.
    Input {
        /// Terminal id.
        terminal: TermId,
        /// Input bytes.
        data: TermBytes,
    },
    /// Resize the PTY.
    Resize {
        /// Terminal id.
        terminal: TermId,
        /// New size.
        size: TermSize,
    },
    /// Subscribe to output. The reply carries an atomic replay snapshot and live frames follow.
    Subscribe {
        /// Terminal id.
        terminal: TermId,
    },
    /// Read the replay snapshot without subscribing.
    Snapshot {
        /// Terminal id.
        terminal: TermId,
    },
    /// Read running-command state.
    State {
        /// Terminal id.
        terminal: TermId,
    },
}

/// Successful terminal replies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TermReply {
    /// Opened.
    Opened {
        /// Terminal information.
        terminal: TermInfo,
    },
    /// Closed.
    Closed,
    /// Listed terminals.
    Listed {
        /// Terminal rows.
        terminals: Vec<TermInfo>,
    },
    /// Input accepted.
    Written,
    /// Resized.
    Resized,
    /// Snapshot without a subscription.
    Snapshot {
        /// Terminal id.
        terminal: TermId,
        /// Absolute byte sequence immediately after `data`.
        next_seq: u64,
        /// Replay bytes. The first byte may be an injected reset after ring wrap.
        data: TermBytes,
    },
    /// Subscription opened with the same atomic replay snapshot.
    Subscribed {
        /// Subscription id on this connection.
        sub: crate::ipc::SubId,
        /// Terminal id.
        terminal: TermId,
        /// Absolute byte sequence immediately after `data`.
        next_seq: u64,
        /// Replay bytes. The first byte may be an injected reset after ring wrap.
        data: TermBytes,
    },
    /// Running state for quit warning.
    State {
        /// Terminal information.
        terminal: TermInfo,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_bytes_round_trip_as_base64() {
        let bytes = TermBytes::new(vec![0, 1, 250, 255]);
        let json = serde_json::to_string(&bytes).expect("serialize");
        assert!(json.starts_with('"'), "{json}");
        assert_eq!(
            serde_json::from_str::<TermBytes>(&json).expect("parse"),
            bytes
        );
        assert!(serde_json::from_str::<TermBytes>("\"not base64 !!!\"").is_err());
    }

    #[test]
    fn size_rejects_zero_and_huge_values() {
        assert!(TermSize::new(0, 24).is_err());
        assert!(TermSize::new(80, 501).is_err());
        assert_eq!(
            TermSize::new(80, 24).map(|s| (s.cols, s.rows)),
            Ok((80, 24))
        );
    }
}
