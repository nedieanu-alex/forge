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
use forge_store::{SqliteStore, Store};
use serde_json::json;
use tokio::sync::oneshot;

/// How long the window (or `ping --spawn`) waits for a freshly started daemon.
const SPAWN_WAIT: Duration = Duration::from_secs(10);
/// First and longest pause between failed reconnect attempts of the window's link.
const RECONNECT_BACKOFF: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(10)];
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
    runtime.block_on(link_loop(
        data,
        exe,
        status,
        stop,
        SPAWN_WAIT,
        RECONNECT_BACKOFF,
    ));
}

/// Connect, stay connected, and when the connection ends reconnect (starting the daemon if it
/// is gone) with a growing pause between failed attempts, until `stop` fires.
async fn link_loop(
    data: &DataDir,
    exe: &Path,
    status: &Mutex<LinkStatus>,
    mut stop: oneshot::Receiver<()>,
    spawn_wait: Duration,
    backoff: [Duration; 2],
) {
    let mut pause = backoff[0];
    loop {
        set_status(status, LinkStatus::Connecting);
        let attempt = tokio::select! {
            _ = &mut stop => return,
            attempt = Client::connect_or_spawn(data, exe, "forge-ui", spawn_wait) => attempt,
        };
        match attempt {
            Ok(client) => {
                pause = backoff[0];
                let pid = client.daemon_pid();
                tracing::info!(pid, "connected to the daemon");
                set_status(status, LinkStatus::Connected { pid });
                // Stay connected until the window goes away (the daemon counts this client)
                // or the daemon goes away.
                tokio::select! {
                    _ = &mut stop => return,
                    () = client.closed() => {
                        tracing::warn!(pid, "the daemon connection ended; reconnecting");
                    }
                }
            }
            Err(err) => {
                tracing::warn!("cannot reach the daemon: {err}");
                set_status(status, LinkStatus::Failed(err.to_string()));
                tokio::select! {
                    _ = &mut stop => return,
                    () = tokio::time::sleep(pause) => {}
                }
                pause = (pause * 2).min(backoff[1]);
            }
        }
    }
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")
}

/// `forge daemon`: serve the data folder until asked to stop or idle.
pub fn run_daemon(data: &DataDir) -> anyhow::Result<ExitCode> {
    tracing::info!(data = %data.root().display(), "daemon starting");
    // The instance lock is taken before the store is opened, so a second daemon never
    // migrates the database of the first.
    let db_path = data.db_path();
    let open_store = move || -> Result<Arc<dyn Store>, DaemonError> {
        Ok(Arc::new(SqliteStore::open(&db_path)?))
    };
    match forge_daemon::run(DaemonConfig::new(data.clone()), open_store) {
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
        // Remember who we asked, then wait for that very process to exit: other clients may
        // still be connected, and a new daemon may already be starting.
        let pid = client.daemon_pid();
        let deadline = tokio::time::Instant::now() + STOP_WAIT;
        // The reply can be lost when the daemon closes first; the process exit is what counts.
        if let Err(err) = client.shutdown().await {
            tracing::debug!("shutdown request: {err}");
        }
        while forge_paths::os::process_alive(pid) {
            if tokio::time::Instant::now() >= deadline {
                anyhow::bail!("the daemon did not stop in time");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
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

    fn scratch(name: &str) -> DataDir {
        let exe = std::env::current_exe().expect("test exe");
        let root = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join(name);
        let _ = std::fs::remove_dir_all(&root);
        DataDir::from_flag(&root).expect("data dir")
    }

    /// An in-process daemon on its own thread; `stop` ends it and waits for it.
    struct InProcessDaemon {
        stop: Option<oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl InProcessDaemon {
        fn start(data: &DataDir) -> Self {
            let (stop, stop_rx) = oneshot::channel::<()>();
            let data = data.clone();
            let thread = std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("runtime");
                let store = SqliteStore::open(&data.db_path()).expect("store");
                let mut config = DaemonConfig::new(data);
                config.idle_exit = None;
                let _ = rt.block_on(forge_daemon::serve(config, Arc::new(store), async move {
                    let _ = stop_rx.await;
                }));
            });
            Self {
                stop: Some(stop),
                thread: Some(thread),
            }
        }

        fn stop(&mut self) {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    impl Drop for InProcessDaemon {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn wait_for(link: &DaemonLink, what: &str, ok: impl Fn(&LinkStatus) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !ok(&link.status()) {
            assert!(Instant::now() < deadline, "{what}: {:?}", link.status());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn link_reconnects_after_the_daemon_goes_away_and_comes_back() {
        let data = scratch("link_reconnect");
        let mut daemon = InProcessDaemon::start(&data);
        let exe = data.root().join("no-such-forge.exe");
        let link = start_link(&data, exe);
        wait_for(&link, "first connect", |s| {
            matches!(s, LinkStatus::Connected { .. })
        });
        daemon.stop();
        wait_for(&link, "notices the loss", |s| {
            !matches!(s, LinkStatus::Connected { .. })
        });
        let mut again = InProcessDaemon::start(&data);
        wait_for(&link, "reconnects", |s| {
            matches!(s, LinkStatus::Connected { .. })
        });
        drop(link);
        again.stop();
    }

    #[test]
    fn a_daemon_that_loses_the_instance_lock_never_opens_the_database() {
        let data = scratch("lock_before_store");
        let held = forge_daemon::InstanceLock::acquire(&data).expect("lock");
        let code = run_daemon(&data).expect("daemon entry");
        assert_eq!(format!("{code:?}"), format!("{:?}", ExitCode::SUCCESS));
        assert!(
            !data.db_path().exists(),
            "the database was opened (and migrated) without the lock"
        );
        drop(held);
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
