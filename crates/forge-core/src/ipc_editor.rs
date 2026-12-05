use serde::{Deserialize, Serialize};

use crate::{EventSeq, ProjectId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "editor_op", rename_all = "snake_case")]
pub enum EditorCall {
    Open {
        project: ProjectId,
        path: String,
        line: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "editor_r", rename_all = "snake_case")]
pub enum EditorReply {
    Asked { event: EventSeq },
}
