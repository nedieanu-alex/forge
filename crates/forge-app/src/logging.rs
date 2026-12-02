//! Logging setup: stderr always, a rolling file under `<data-dir>/logs` when a data folder is given.

use anyhow::Context as _;
use forge_paths::DataDir;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Keeps the background log writer alive; drop it only when the program ends.
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Install the global tracing subscriber.
pub fn init(data: Option<&DataDir>, level: LevelFilter) -> anyhow::Result<LogGuard> {
    let (file_layer, guard) = match data {
        Some(dir) => {
            let logs = dir.logs_dir().context("cannot create the logs folder")?;
            let appender = RollingFileAppender::builder()
                .rotation(Rotation::DAILY)
                .filename_prefix("forge")
                .filename_suffix("log")
                .max_log_files(14)
                .build(&logs)
                .context("cannot open the log file")?;
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(writer);
            (Some(layer), Some(guard))
        }
        None => (None, None),
    };
    tracing_subscriber::registry()
        .with(level)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(file_layer)
        .try_init()
        .context("cannot install the log subscriber")?;
    if data.is_none() {
        tracing::info!("no --data-dir: file logging off");
    }
    Ok(LogGuard { _file: guard })
}
