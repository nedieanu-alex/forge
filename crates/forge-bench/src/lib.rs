//! Code-index benchmark harness. The default fake engine proves the harness offline;
//! real engines are opt-in because they spend the user's tokens.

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

#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    #[error("suite error: {0}")]
    Suite(String),
    #[error("engine error: {0}")]
    Engine(String),
    #[error("CodeGraph not installed")]
    IndexNotInstalled,
    #[error("index error: {0}")]
    Index(String),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("process error: {0}")]
    Process(String),
    #[error("paths error: {0}")]
    Paths(String),
    #[error("report json: {0}")]
    Json(#[source] serde_json::Error),
}

pub(crate) fn io_error(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> BenchError {
    let path = path.into();
    move |source| BenchError::Io { path, source }
}
