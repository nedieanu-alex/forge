//! Code-index benchmark harness. The default fake engine proves the harness offline;
//! real engines are opt-in because they spend the user's tokens.

// The bench adapter is compiled against this crate boundary; S1 fills in the public types.
extern crate forge_index;

pub mod arm;
pub mod check;
pub mod cli;
pub mod engine;
pub mod index;
pub mod report;
pub mod run;
pub mod stats;
pub mod suite;

use std::io;
use std::path::PathBuf;

/// Errors the benchmark harness can return.
#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    /// The suite file is invalid.
    #[error("suite error: {0}")]
    Suite(String),
    /// An engine selection is not allowed.
    #[error("engine error: {0}")]
    Engine(String),
    /// The requested index backend is not installed.
    #[error("CodeGraph not installed")]
    IndexNotInstalled,
    /// An index operation failed.
    #[error("index error: {0}")]
    Index(String),
    /// A benchmark file operation failed.
    #[error("{path}: {source}")]
    Io {
        /// The path involved.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// A benchmark process failed before it could be measured.
    #[error("process error: {0}")]
    Process(String),
    /// Report serialization failed.
    #[error("report json: {0}")]
    Json(#[source] serde_json::Error),
}

pub(crate) fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> BenchError {
    let path = path.into();
    move |source| BenchError::Io { path, source }
}
