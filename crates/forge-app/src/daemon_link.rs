//! The window's link to the daemon, and the headless `daemon` / `ping` commands.
//!
//! The link runs on its own thread so the first frame never waits for the daemon.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use forge_core::{NewEvent, Topic};
use forge_daemon::client::{Client, ClientError};
use forge_daemon::{DaemonConfig, DaemonError};
use forge_paths::DataDir;
use forge_store::SqliteStore;
use serde_json::json;
use tokio::sync::oneshot;

/// How long the window (or `ping --spawn`) waits for a freshly started daemon.
const SPAWN_WAIT: Duration = Duration::from_secs(10);
/// A replay is considered finished after this much silence.
const REPLAY_QUIET: Duration = Duration::from_millis(250);
/// How long `daemon --stop` waits for the daemon to disappear.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// Where the connection stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus {
    /// Still connecting (or starting the daemon).
    Connecting,
    /// Connected to the daemon with this process id.
    Connected { pid: u32 },
    /// Could not connect; the text says why.
    Failed(String),
}

/// A background connection to the daemon. Dropping it disconnects.
pub struct DaemonLink {
    status: Arc<Mutex<LinkStatus>>,
    stop: Option<oneshot::Sender<()>>,
}

impl DaemonLink {
    /// The current status. Read by tests now; the status bar will show it in a later milestone.
    #[allow(dead_code)]
    pub fn status(&self) -> LinkStatus {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| LinkStatus::Failed("status lock poisoned".into()))
    }
}

impl Drop for DaemonLink {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

fn set_status(status: &Mutex<LinkStatus>, value: LinkStatus) {
    if let Ok(mut guard) = status.lock() {
        *guard = value;
    }
}

/// Connect to the daemon in the background, starting it (`<exe> daemon`) when it is not running.
/// Returns at once; the result is logged and readable through [`DaemonLink::status`].
pub fn start_link(data: &DataDir, exe: PathBuf) -> DaemonLink {
    let status = Arc::new(Mutex::new(LinkStatus::Connecting));
    let (stop_tx, stop_rx) = oneshot::channel();
    let thread_status = Arc::clone(&status);
    let data = data.clone();
    let spawned = std::thread::Builder::new()
        .name("daemon-link".into())
        .spawn(move || link_thread(&data, &exe, &thread_status, stop_rx));
    if let Err(err) = spawned {
        tracing::warn!("cannot start the daemon link thread: {err}");
        set_status(&status, LinkStatus::Failed(err.to_string()));
    }
    DaemonLink {
        status,
        stop: Some(stop_tx),
    }
}

fn link_thread(
    data: &DataDir,
    exe: &Path,
    status: &Mutex<LinkStatus>,
    stop: oneshot::Receiver<()>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            tracing::warn!("daemon link: no runtime: {err}");
            set_status(status, LinkStatus::Failed(err.to_string()));
            return;
        }
    };
    runtime.block_on(async {
        match Client::connect_or_spawn(data, exe, "forge-ui", SPAWN_WAIT).await {
            Ok(client) => {
                let pid = client.daemon_pid();
                tracing::info!(pid, "connected to the daemon");
                set_status(status, LinkStatus::Connected { pid });
                // Stay connected until the window goes away: the daemon counts this client.
                let _ = stop.await;
                drop(client);
            }
            Err(err) => {
                tracing::warn!("cannot reach the daemon: {err}");
                set_status(status, LinkStatus::Failed(err.to_string()));
            }
        }
    });
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")
}

/// `forge daemon`: serve the data folder until asked to stop or idle.
pub fn run_daemon(data: &DataDir) -> anyhow::Result<ExitCode> {
    let store = SqliteStore::open(&data.db_path()).context("cannot open the database")?;
    tracing::info!(data = %data.root().display(), "daemon starting");
    match forge_daemon::run(DaemonConfig::new(data.clone()), Arc::new(store)) {
        Ok(()) => {
            tracing::info!("daemon stopped");
            Ok(ExitCode::SUCCESS)
        }
        Err(DaemonError::AlreadyRunning) => {
            tracing::info!("another daemon already serves this data folder");
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => Err(anyhow::Error::new(err).context("the daemon failed")),
    }
}

/// `forge daemon --stop`: ask the daemon to exit and wait until it is gone.
/// No daemon running is fine (exit 0).
pub fn stop_daemon(data: &DataDir) -> anyhow::Result<ExitCode> {
    runtime()?.block_on(async {
        let client = match Client::connect(data, "forge-stop").await {
            Ok(client) => client,
            Err(ClientError::NotRunning) => {
                println!("no daemon is running");
                return Ok(ExitCode::SUCCESS);
            }
            Err(err) => return Err(anyhow::Error::new(err).context("cannot reach the daemon")),
        };
        client.shutdown().await.context("shutdown request failed")?;
        let deadline = tokio::time::Instant::now() + STOP_WAIT;
        loop {
            match Client::connect(data, "forge-stop").await {
                Err(ClientError::NotRunning) => break,
                Ok(other) if tokio::time::Instant::now() < deadline => {
                    drop(other);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Ok(_) | Err(_) => anyhow::bail!("the daemon did not stop in time"),
            }
        }
        println!("daemon stopped");
        Ok(ExitCode::SUCCESS)
    })
}

/// `forge ping`: connect (starting the daemon when `spawn`), optionally publish one event, and
/// print one JSON line `{pid, seq, replayed}`. `seq` is the published event's number (or null);
/// `replayed` lists the `ping` events the daemon replayed before this publish.
pub fn ping_main(data: &DataDir, spawn: bool, publish: Option<String>) -> anyhow::Result<ExitCode> {
    let exe = std::env::current_exe().context("cannot find forge.exe")?;
    runtime()?.block_on(async {
        let mut client = if spawn {
            Client::connect_or_spawn(data, &exe, "forge-ping", SPAWN_WAIT).await
        } else {
            Client::connect(data, "forge-ping").await
        }
        .context("cannot connect to the daemon")?;
        let topic = Topic::new("ping");
        client
            .subscribe(None, Some(topic.clone()))
            .await
            .context("subscribe failed")?;
        let mut replayed = Vec::new();
        while let Ok(Ok((_, event))) = tokio::time::timeout(REPLAY_QUIET, client.next_event()).await
        {
            replayed.push(event.seq.0);
        }
        let seq = match publish {
            Some(text) => Some(
                client
                    .publish(NewEvent {
                        topic,
                        kind: "ping".into(),
                        payload: json!({ "text": text }),
                    })
                    .await
                    .context("publish failed")?
                    .0,
            ),
            None => None,
        };
        let line = json!({ "pid": client.daemon_pid(), "seq": seq, "replayed": replayed });
        println!("{line}");
        Ok(ExitCode::SUCCESS)
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn link_fails_cleanly_when_the_exe_cannot_start() {
        let exe = std::env::current_exe().expect("test exe");
        let root = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join("link_fail");
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::from_flag(&root).expect("data dir");
        let link = start_link(&data, root.join("no-such-forge.exe"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while link.status() == LinkStatus::Connecting && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            matches!(link.status(), LinkStatus::Failed(_)),
            "{:?}",
            link.status()
        );
    }

    #[test]
    fn start_link_returns_before_the_connection_is_made() {
        let exe = std::env::current_exe().expect("test exe");
        let root = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join("link_nonblocking");
        let _ = std::fs::remove_dir_all(&root);
        let data = DataDir::from_flag(&root).expect("data dir");
        let started = Instant::now();
        let _link = start_link(&data, root.join("no-such-forge.exe"));
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
