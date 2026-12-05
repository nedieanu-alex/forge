//! Terminal IPC types. PTY bytes are base64 strings at the wire boundary and typed bytes inside.

use std::path::PathBuf;

use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{ProjectId, SessionId};

/// Daemon-chosen terminal id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TermId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermKind {
    Shell,
    DevServer,
    Task,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub cols: u16,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSpec {
    pub project: ProjectId,
    /// Shell or task working folder, normally the project root.
    pub cwd: PathBuf,
    pub kind: TermKind,
    pub size: TermSize,
    /// A command line to run through the shell. `None` opens an interactive shell.
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<SessionId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermExit {
    pub code: Option<u32>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermInfo {
    pub id: TermId,
    pub project: ProjectId,
    pub kind: TermKind,
    pub cwd: PathBuf,
    pub shell: PathBuf,
    pub size: TermSize,
    /// Whether a foreground or child command is running.
    pub running: bool,
    pub exit: Option<TermExit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<SessionId>,
}

/// A byte chunk encoded once at the IPC boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermBytes(Vec<u8>);

impl TermBytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }

    /// Encoded length on the wire.
    pub fn len(&self) -> usize {
        self.0.len()
    }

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
    Open {
        spec: TermSpec,
    },
    /// Close a terminal and kill its process tree.
    Close {
        terminal: TermId,
    },
    List {
        project: ProjectId,
    },
    Input {
        terminal: TermId,
        data: TermBytes,
    },
    Resize {
        terminal: TermId,
        size: TermSize,
    },
    /// Subscribe to output. The reply carries an atomic replay snapshot and live frames follow.
    Subscribe {
        terminal: TermId,
    },
    Snapshot {
        terminal: TermId,
    },
    State {
        terminal: TermId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TermReply {
    Opened {
        terminal: TermInfo,
    },
    Closed,
    Listed {
        terminals: Vec<TermInfo>,
    },
    Written,
    Resized,
    Snapshot {
        terminal: TermId,
        /// Absolute byte sequence immediately after `data`.
        next_seq: u64,
        /// Replay bytes. The first byte may be an injected reset after ring wrap.
        data: TermBytes,
    },
    Subscribed {
        sub: crate::ipc::SubId,
        terminal: TermId,
        /// Absolute byte sequence immediately after `data`.
        next_seq: u64,
        /// Replay bytes. The first byte may be an injected reset after ring wrap.
        data: TermBytes,
    },
    State {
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
    fn term_spec_without_opened_by_still_parses() {
        let old =
            r#"{"project":3,"cwd":"p","kind":"shell","size":{"cols":80,"rows":24},"command":null}"#;
        let spec: TermSpec = serde_json::from_str(old).expect("parse");
        assert_eq!(spec.opened_by, None);
        let json = serde_json::to_string(&spec).expect("serialize");
        assert!(!json.contains("opened_by"), "{json}");

        let info = r#"{"id":1,"project":3,"kind":"task","cwd":"p","shell":"sh","size":{"cols":80,"rows":24},"running":false,"exit":null}"#;
        let info: TermInfo = serde_json::from_str(info).expect("parse");
        assert_eq!(info.opened_by, None);

        let owned = TermSpec {
            opened_by: Some(SessionId(42)),
            ..spec
        };
        let json = serde_json::to_string(&owned).expect("serialize");
        assert!(json.contains("\"opened_by\":42"), "{json}");
        assert_eq!(
            serde_json::from_str::<TermSpec>(&json).expect("parse"),
            owned
        );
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
