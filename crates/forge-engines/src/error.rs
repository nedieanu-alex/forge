//! Error type for every engine backend failure.

/// Errors from detection, launch construction, process supervision and API backends.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// A paths-layer failure.
    #[error("engine paths: {0}")]
    Paths(#[from] forge_paths::PathsError),
    /// The process could not be spawned.
    #[error("spawn: {0}")]
    Spawn(#[source] std::io::Error),
    /// The process misbehaved or ended unexpectedly.
    #[error("process: {0}")]
    Process(String),
    /// The output stream could not be parsed.
    #[error("parse: {0}")]
    Parse(String),
    /// An HTTP backend failed. The message is sanitized: no Authorization header,
    /// API key, request body or full response body.
    #[error("http: {0}")]
    Http(String),
    /// Invalid or missing configuration.
    #[error("configuration: {0}")]
    Config(String),
    /// The engine does not support the requested operation.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
}
