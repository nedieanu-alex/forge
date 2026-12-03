//! Logging setup: stderr always, a rolling file under `<data-dir>/logs` when a data folder is given.

use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use forge_paths::DataDir;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Forge keeps at most five log files of two MiB each per process kind (`forge`, `daemon`).
const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOG_FILES: usize = 5;

/// A size-capped rolling writer. Unlike tracing-appender's date-only roller this rotates before
/// a file can grow past the cap, then prunes the oldest `prefix*.log` files. The active file is
/// always the date-named base file; rotated copies gain `.N` before `.log`.
struct SizeCappedAppender {
    dir: PathBuf,
    prefix: String,
    max_file_bytes: u64,
    max_files: usize,
    file: Option<File>,
    written: u64,
    sequence: u64,
}

impl SizeCappedAppender {
    fn new(dir: &Path, prefix: &str, max_file_bytes: u64, max_files: usize) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let mut appender = Self {
            dir: dir.to_path_buf(),
            prefix: prefix.to_owned(),
            max_file_bytes,
            max_files,
            file: None,
            written: 0,
            sequence: 0,
        };
        appender.sequence = appender.highest_sequence();
        if appender
            .base_path()
            .metadata()
            .map(|metadata| metadata.len())
            .unwrap_or(0)
            >= max_file_bytes
        {
            appender.rotate_closed()?;
        }
        appender.open_base()?;
        let active = appender.base_path();
        appender.prune(appender.max_files, Some(&active));
        Ok(appender)
    }

    fn date() -> String {
        let date = time::OffsetDateTime::now_utc().date();
        format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            u8::from(date.month()),
            date.day()
        )
    }

    fn base_path(&self) -> PathBuf {
        self.dir
            .join(format!("{}.{}.log", self.prefix, Self::date()))
    }

    fn rotated_path(&self, sequence: u64) -> PathBuf {
        self.dir
            .join(format!("{}.{}.{}.log", self.prefix, Self::date(), sequence))
    }

    fn highest_sequence(&self) -> u64 {
        let stem = format!("{}.{}.", self.prefix, Self::date());
        std::fs::read_dir(&self.dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .filter_map(|name| {
                name.strip_prefix(&stem)?
                    .strip_suffix(".log")?
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0)
    }

    fn open_base(&mut self) -> io::Result<()> {
        let path = self.base_path();
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        self.written = file.metadata()?.len();
        self.file = Some(file);
        Ok(())
    }

    fn rotate_closed(&mut self) -> io::Result<()> {
        self.sequence += 1;
        let base = self.base_path();
        if base.exists() {
            std::fs::rename(base, self.rotated_path(self.sequence))?;
        }
        // The fresh active file is opened after rotation, so only max_files - 1 older
        // files can fit under the total cap.
        self.prune(self.max_files.saturating_sub(1), None);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        self.rotate_closed()?;
        self.open_base()
    }

    fn prune(&self, capacity: usize, protect: Option<&Path>) {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&self.dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_name()?.to_str()?;
                if !name.starts_with(&self.prefix) || !name.ends_with(".log") {
                    return None;
                }
                let modified = entry.metadata().ok()?.modified().ok()?;
                Some((modified, path))
            })
            .collect();
        files.sort_by_key(|(modified, _)| *modified);
        while files.len() > capacity {
            let Some(index) = files
                .iter()
                .position(|(_, path)| Some(path.as_path()) != protect)
            else {
                break;
            };
            let (_, path) = files.remove(index);
            let _ = std::fs::remove_file(path);
        }
    }
}

impl io::Write for SizeCappedAppender {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.written >= self.max_file_bytes {
            self.rotate()?;
        }
        let room = self.max_file_bytes.saturating_sub(self.written);
        let count = room.min(buf.len() as u64) as usize;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "the log file size cap is zero",
            ));
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "the log file is not open"))?;
        let written = file.write(&buf[..count])?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

/// Keeps the background log writer alive; drop it only when the program ends.
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Build the size-capped rolling file layer (`forge*.log`, five files of at most 2 MiB kept)
/// writing into `dir`.
///
/// The returned guard flushes the background writer when dropped.
pub fn file_layer<S>(dir: &Path, prefix: &str) -> anyhow::Result<(impl Layer<S>, WorkerGuard)>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    file_layer_with_limits(dir, prefix, MAX_LOG_FILE_BYTES, MAX_LOG_FILES)
}

/// Like [`file_layer`], with explicit caps so the size test does not write megabytes.
fn file_layer_with_limits<S>(
    dir: &Path,
    prefix: &str,
    max_file_bytes: u64,
    max_files: usize,
) -> anyhow::Result<(impl Layer<S>, WorkerGuard)>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let appender = SizeCappedAppender::new(dir, prefix, max_file_bytes, max_files)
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
    fn old_log_files_are_pruned_on_open() {
        let root = scratch("logs_pruned_on_open");
        for n in 0..6 {
            std::fs::write(root.join(format!("forge.2000-01-0{n}.log")), b"old").expect("old log");
        }
        let (_layer, guard) =
            file_layer_with_limits::<tracing_subscriber::Registry>(&root, "forge", 1024, 5)
                .expect("file layer");
        drop(guard);
        let files = entries(&root);
        assert!(files.len() <= 5, "files: {files:?}");
    }

    #[test]
    fn logs_are_capped() {
        let root = scratch("logs_capped");
        let (layer, guard) = file_layer_with_limits(&root, "forge", 1024, 5).expect("file layer");
        let subscriber = tracing_subscriber::registry().with(layer);
        let line = "x".repeat(256);
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..30 {
                tracing::info!(line = %line, "capped");
            }
        });
        drop(guard);
        let files = entries(&root);
        assert!(files.len() <= 5, "files: {files:?}");
        for file in &files {
            let len = std::fs::metadata(file).expect("metadata").len();
            assert!(len <= 1024, "{} is {len} bytes", file.display());
        }
        let total: u64 = files
            .iter()
            .map(|file| std::fs::metadata(file).expect("metadata").len())
            .sum();
        assert!(total <= 5 * 1024, "total {total}");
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
