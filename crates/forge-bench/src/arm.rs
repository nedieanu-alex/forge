use serde::{Deserialize, Serialize};

use crate::BenchError;

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    /// Grep and file reads only.
    None,
    CodeGraph,
}

impl Arm {
    /// Stable lowercase name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Arm::None => "none",
            Arm::CodeGraph => "codegraph",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, BenchError> {
        match raw {
            "none" => Ok(Arm::None),
            "codegraph" => Ok(Arm::CodeGraph),
            _ => Err(BenchError::Suite(format!(
                "unknown arm {raw:?} (use none or codegraph)"
            ))),
        }
    }
}
