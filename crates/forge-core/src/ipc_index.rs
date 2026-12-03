//! Index IPC envelope. The operation and success types live in `crate::index`; this wrapper
//! keeps backend failures inside the reply so `IpcError` remains transport/policy level.

use serde::{Deserialize, Serialize};

use crate::index::{IndexError, IndexReply};

/// Reply payload for every index request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexResponse {
    /// Domain result.
    pub result: Result<IndexReply, IndexError>,
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::ProjectId;
    use crate::index::{ExploreQuery, Explored, IndexCall, IndexKind, IndexPhase, IndexView};

    #[test]
    fn index_wire_json_snapshot() {
        let calls = vec![
            IndexCall::Status,
            IndexCall::InstallPlan {
                dest: PathBuf::from("tools"),
            },
            IndexCall::Install {
                dest: PathBuf::from("tools"),
                version: "1.6.7".into(),
                c_confirmed: false,
            },
            IndexCall::Refresh {
                project: ProjectId(3),
                full: true,
            },
            IndexCall::SetAuto { auto: true },
            IndexCall::Explore {
                query: ExploreQuery::new("where is the index built")
                    .unwrap_or_else(|err| panic!("{err}")),
            },
        ];
        insta::assert_json_snapshot!("index_wire_calls", calls);

        let reply = IndexResponse {
            result: Ok(IndexReply::View {
                view: IndexView {
                    backend: IndexKind::CodeGraph,
                    version: Some("1.6.7".into()),
                    auto: true,
                    projects: vec![(
                        ProjectId(3),
                        IndexPhase::Ready {
                            files: 10,
                            symbols: 20,
                            synced_ms: 123,
                        },
                    )],
                },
            }),
        };
        insta::assert_json_snapshot!("index_wire_reply", reply);

        let explored = IndexResponse {
            result: Ok(IndexReply::Explored {
                explored: Explored::new("answer", false),
            }),
        };
        insta::assert_json_snapshot!("index_wire_explored", explored);
    }
}
