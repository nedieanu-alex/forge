//! Wire types for the UI <-> daemon connection. Frames are NDJSON, one message per line.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{Event, EventSeq, NewEvent, Topic, UnixMs};

/// Version of this protocol; the daemon rejects a different one.
pub const PROTOCOL_VERSION: u32 = 1;
/// Longest allowed frame (one line), in bytes.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// How long a new connection has to send `Hello`.
pub const HELLO_TIMEOUT_MS: u64 = 2_000;

/// Client-chosen id that pairs a response with its request.
pub type RequestId = u64;
/// Daemon-chosen id of one subscription.
pub type SubId = u64;

/// A message from a client to the daemon.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    /// First frame of every connection.
    Hello {
        /// The secret from `<data>/ipc/token`.
        token: String,
        /// The protocol the client speaks.
        protocol: u32,
        /// Who is connecting, for logs.
        client: String,
    },
    /// A request; answered by one `ServerMsg::Response`.
    Request {
        /// Pairs the response with this request.
        id: RequestId,
        /// What is asked.
        req: Request,
    },
}

// Hand-written so the Hello token never reaches a log through `{:?}`.
impl std::fmt::Debug for ClientMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientMsg::Hello {
                protocol, client, ..
            } => f
                .debug_struct("Hello")
                .field("token", &"<redacted>")
                .field("protocol", protocol)
                .field("client", client)
                .finish(),
            ClientMsg::Request { id, req } => f
                .debug_struct("Request")
                .field("id", id)
                .field("req", req)
                .finish(),
        }
    }
}

/// What a client can ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Liveness check.
    Ping,
    /// Daemon status.
    Status,
    /// Append an event and broadcast it.
    Publish {
        /// The event to publish.
        event: NewEvent,
    },
    /// Replay events after `after`, then stream live ones.
    Subscribe {
        /// Last seq the client has seen; `None` replays everything.
        after: Option<EventSeq>,
        /// Only this topic; `None` means all.
        topic: Option<Topic>,
    },
    /// Stop a subscription.
    Unsubscribe {
        /// The subscription to stop.
        sub: SubId,
    },
    /// Ask the daemon to exit.
    Shutdown,
}

/// A message from the daemon to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Answer to an accepted `Hello`.
    Welcome {
        /// The protocol the daemon speaks.
        protocol: u32,
        /// The daemon's process id.
        daemon_pid: u32,
    },
    /// Answer to one request.
    Response {
        /// The request this answers.
        id: RequestId,
        /// Success or failure.
        result: Result<Reply, IpcError>,
    },
    /// A streamed event for a subscription.
    Event {
        /// The subscription it belongs to.
        sub: SubId,
        /// The event.
        event: Event,
    },
    /// The daemon is closing this connection.
    Bye {
        /// Why.
        reason: IpcError,
    },
}

/// Successful answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "r", rename_all = "snake_case")]
pub enum Reply {
    /// Answer to `Ping`.
    Pong,
    /// Answer to `Status`.
    Status(DaemonStatus),
    /// Answer to `Publish`.
    Published {
        /// The sequence number given to the event.
        seq: EventSeq,
    },
    /// Answer to `Subscribe`.
    Subscribed {
        /// The new subscription's id.
        sub: SubId,
    },
    /// Answer to `Unsubscribe`.
    Unsubscribed,
    /// Answer to `Shutdown`.
    ShuttingDown,
}

/// What `Status` reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// The daemon's process id.
    pub pid: u32,
    /// When the daemon started.
    pub started_at_ms: UnixMs,
    /// The data folder it serves.
    pub data_dir: PathBuf,
    /// Store schema version.
    pub schema_version: u32,
    /// Connected clients.
    pub clients: u32,
    /// Newest event seq, if any.
    pub last_seq: Option<EventSeq>,
}

/// A failure sent over the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct IpcError {
    /// Machine-readable class.
    pub code: IpcErrorCode,
    /// Human-readable detail; never contains the token.
    pub message: String,
}

/// Classes of IPC failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcErrorCode {
    /// The token did not match.
    BadToken,
    /// Protocol versions differ.
    BadProtocol,
    /// A request came before `Hello`.
    HelloRequired,
    /// A frame exceeded `MAX_FRAME_BYTES`.
    FrameTooLarge,
    /// The frame was not a valid message.
    BadRequest,
    /// The store failed.
    Store,
    /// Anything else.
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectId, Topic};

    fn event() -> NewEvent {
        NewEvent {
            topic: Topic::project(ProjectId(1)),
            kind: "note".into(),
            payload: serde_json::json!({"k": 1}),
        }
    }

    #[test]
    fn hello_debug_redacts_the_token() {
        let hello = ClientMsg::Hello {
            token: "s3cret-token-value".into(),
            protocol: PROTOCOL_VERSION,
            client: "test".into(),
        };
        let text = format!("{hello:?} {hello:#?}");
        assert!(!text.contains("s3cret-token-value"), "{text}");
        assert!(text.contains("redacted"));
    }

    #[test]
    fn client_messages_snapshot() {
        let msgs = vec![
            ClientMsg::Hello {
                token: "sample-token".into(),
                protocol: PROTOCOL_VERSION,
                client: "test".into(),
            },
            ClientMsg::Request {
                id: 1,
                req: Request::Ping,
            },
            ClientMsg::Request {
                id: 2,
                req: Request::Publish { event: event() },
            },
            ClientMsg::Request {
                id: 3,
                req: Request::Subscribe {
                    after: Some(EventSeq(5)),
                    topic: None,
                },
            },
            ClientMsg::Request {
                id: 4,
                req: Request::Unsubscribe { sub: 7 },
            },
            ClientMsg::Request {
                id: 5,
                req: Request::Shutdown,
            },
        ];
        insta::assert_json_snapshot!(msgs);
    }

    #[test]
    fn server_messages_snapshot() {
        let msgs = vec![
            ServerMsg::Welcome {
                protocol: PROTOCOL_VERSION,
                daemon_pid: 42,
            },
            ServerMsg::Response {
                id: 1,
                result: Ok(Reply::Pong),
            },
            ServerMsg::Response {
                id: 2,
                result: Ok(Reply::Status(DaemonStatus {
                    pid: 42,
                    started_at_ms: 1000,
                    data_dir: PathBuf::from("data"),
                    schema_version: 1,
                    clients: 1,
                    last_seq: Some(EventSeq(3)),
                })),
            },
            ServerMsg::Response {
                id: 3,
                result: Err(IpcError {
                    code: IpcErrorCode::BadRequest,
                    message: "nope".into(),
                }),
            },
            ServerMsg::Event {
                sub: 7,
                event: Event {
                    seq: EventSeq(9),
                    at_ms: 2000,
                    topic: Topic::daemon(),
                    kind: "note".into(),
                    payload: serde_json::Value::Null,
                },
            },
            ServerMsg::Bye {
                reason: IpcError {
                    code: IpcErrorCode::BadToken,
                    message: "bad token".into(),
                },
            },
        ];
        insta::assert_json_snapshot!(msgs);
    }

    #[test]
    fn messages_round_trip() {
        let msg = ClientMsg::Request {
            id: 9,
            req: Request::Publish { event: event() },
        };
        let line = serde_json::to_string(&msg).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<ClientMsg>(&line).unwrap(), msg);

        let reply = ServerMsg::Response {
            id: 1,
            result: Ok(Reply::Published { seq: EventSeq(2) }),
        };
        let line = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<ServerMsg>(&line).unwrap(), reply);
    }
}
