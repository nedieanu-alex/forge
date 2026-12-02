//! Logging setup: stderr always, a rolling file under `<data-dir>/logs` when a data folder is given.

use std::path::Path;

use anyhow::Context as _;
use forge_paths::DataDir;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Keeps the background log writer alive; drop it only when the program ends.
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Build the daily rolling file layer (`forge*.log`, 14 files kept) writing into `dir`.
///
/// The returned guard flushes the background writer when dropped.
pub fn file_layer<S>(dir: &Path, prefix: &str) -> anyhow::Result<(impl Layer<S>, WorkerGuard)>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix("log")
        .max_log_files(14)
        .build(dir)
        .context("cannot open the log file")?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer);
    Ok((layer, guard))
}

/// Install the global tracing subscriber.
///
/// Returns an error (never panics) if a global subscriber is already installed.
pub fn init(data: Option<&DataDir>, level: LevelFilter, prefix: &str) -> anyhow::Result<LogGuard> {
    let (file_layer, guard) = match data {
        Some(dir) => {
            let logs = dir.logs_dir().context("cannot create the logs folder")?;
            let (layer, guard) = file_layer(&logs, prefix)?;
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
        tracing::debug!("no data folder: file logging off");
    }
    Ok(LogGuard { _file: guard })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A fresh scratch folder next to the test binary (inside the cargo target dir).
    fn scratch(name: &str) -> PathBuf {
        let exe = std::env::current_exe().expect("test exe path");
        let base = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create scratch");
        base
    }

    fn entries(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").path())
            .collect()
    }

    #[test]
    fn file_log_lands_in_data_dir_logs() {
        let root = scratch("file_log");
        let data = DataDir::from_flag(&root).expect("data dir");
        let logs = data.logs_dir().expect("logs dir");
        let (layer, guard) = file_layer(&logs, "forge").expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("hello-from-forge-test");
        });
        drop(guard);
        let log = entries(&logs)
            .into_iter()
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("forge") && n.ends_with(".log"))
            })
            .expect("a forge*.log file");
        let text = std::fs::read_to_string(log).expect("read log");
        assert!(text.contains("hello-from-forge-test"), "log was: {text}");
    }

    #[test]
    fn file_layer_on_invalid_dir_returns_error() {
        let base = scratch("invalid_dir");
        let file = base.join("plain.txt");
        std::fs::write(&file, b"x").expect("write file");
        // A folder "under" a file can never be created.
        let bad = file.join("logs");
        let result = file_layer::<tracing_subscriber::Registry>(&bad, "forge");
        let err = result.err().expect("must be an error, not a panic");
        assert!(
            format!("{err:#}").contains("cannot open the log file"),
            "got {err:#}"
        );
        assert!(file.is_file());
    }

    #[test]
    fn log_file_name_is_forge_date_log() {
        let root = scratch("file_name");
        let (layer, guard) = file_layer(&root, "forge").expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || tracing::info!("name-check"));
        drop(guard);
        let names: Vec<String> = entries(&root)
            .iter()
            .filter_map(|p| p.file_name()?.to_str().map(str::to_owned))
            .collect();
        assert_eq!(names.len(), 1, "exactly one log file: {names:?}");
        let name = &names[0];
        // forge.YYYY-MM-DD.log
        let date = name
            .strip_prefix("forge.")
            .and_then(|r| r.strip_suffix(".log"))
            .unwrap_or_else(|| panic!("unexpected log file name {name}"));
        let parts: Vec<&str> = date.split('-').collect();
        assert_eq!(parts.len(), 3, "date part {date}");
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [4, 2, 2],
            "date part {date}"
        );
        assert!(parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())));
    }

    #[test]
    fn daemon_prefix_names_the_log_file() {
        let root = scratch("daemon_prefix");
        let (layer, guard) = file_layer(&root, "daemon").expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || tracing::info!("from-daemon"));
        drop(guard);
        let name = entries(&root)
            .pop()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .expect("log file");
        assert!(
            name.starts_with("daemon.") && name.ends_with(".log"),
            "{name}"
        );
    }

    #[test]
    fn logging_writes_nothing_outside_the_data_dir() {
        let parent = scratch("outside");
        let root = parent.join("data");
        let before = entries(&parent);
        assert!(before.is_empty());
        let data = DataDir::from_flag(&root).expect("data dir");
        let logs = data.logs_dir().expect("logs dir");
        let (layer, guard) = file_layer(&logs, "forge").expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || tracing::info!("inside-only"));
        drop(guard);
        assert_eq!(entries(&parent), vec![root.clone()], "only the data dir");
        assert_eq!(
            entries(&root),
            vec![logs.clone()],
            "only logs/ in the data dir"
        );
        assert_eq!(entries(&logs).len(), 1);
    }

    #[test]
    fn log_lines_have_no_ansi_escapes() {
        let root = scratch("no_ansi");
        let (layer, guard) = file_layer(&root, "forge").expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || tracing::warn!("plain-text"));
        drop(guard);
        let log = entries(&root).pop().expect("log file");
        let text = std::fs::read_to_string(log).expect("read");
        assert!(
            text.contains("plain-text") && !text.contains('\u{1b}'),
            "{text:?}"
        );
    }

    #[test]
    fn init_with_unusable_logs_dir_is_an_error_not_a_panic() {
        let root = scratch("init_bad");
        let data = DataDir::from_flag(&root).expect("data dir");
        std::fs::write(root.join("logs"), b"x").expect("logs as file");
        assert!(init(Some(&data), LevelFilter::INFO, "forge").is_err());
    }

    #[test]
    fn no_data_dir_means_no_files() {
        let watched = scratch("no_files");
        let cwd = std::env::current_dir().expect("cwd");
        let before = entries(&cwd).len();
        assert!(init(None, LevelFilter::INFO, "forge").is_ok());
        // A second global init returns an error instead of panicking.
        assert!(init(None, LevelFilter::INFO, "forge").is_err());
        assert!(entries(&watched).is_empty());
        assert_eq!(entries(&cwd).len(), before);
        assert!(!cwd.join("logs").exists());
    }
}
