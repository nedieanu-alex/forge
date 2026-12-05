#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use common::{MemStore, config, data_dir, start};
use forge_daemon::client::{Client, ClientError, SpawnedDaemon};
use forge_daemon::{DaemonError, serve};
use forge_paths::DataDir;
use tokio::task::JoinHandle;

const WAIT: Duration = Duration::from_secs(10);

struct InProcess(JoinHandle<Result<(), DaemonError>>);

impl SpawnedDaemon for InProcess {
    fn has_exited(&mut self) -> bool {
        self.0.is_finished()
    }
}

fn spawner(
    data: &DataDir,
    build: &str,
    count: Arc<AtomicU32>,
) -> impl FnMut() -> Result<InProcess, ClientError> {
    let data = data.clone();
    let build = build.to_owned();
    move || {
        count.fetch_add(1, Ordering::SeqCst);
        let mut cfg = config(&data);
        cfg.build = Some(build.clone());
        let store = Arc::new(MemStore::default());
        Ok(InProcess(tokio::spawn(serve(
            cfg,
            store,
            std::future::pending::<()>(),
        ))))
    }
}

fn with_build(data: &DataDir, build: &str) -> forge_daemon::DaemonConfig {
    let mut cfg = config(data);
    cfg.build = Some(build.to_owned());
    cfg
}

#[tokio::test]
async fn idle_daemon_of_another_build_is_replaced() {
    let data = data_dir("rebuild-idle");
    let old = start(with_build(&data, "old"), Arc::new(MemStore::default())).await;
    let spawns = Arc::new(AtomicU32::new(0));
    let client = Client::connect_or_spawn_with(
        &data,
        "forge-ui",
        WAIT,
        Some("new"),
        spawner(&data, "new", Arc::clone(&spawns)),
    )
    .await
    .unwrap();
    assert_eq!(client.daemon_build(), Some("new"));
    assert!(spawns.load(Ordering::SeqCst) >= 1);
    client.ping().await.unwrap();
    tokio::time::timeout(WAIT, old.task)
        .await
        .expect("the old daemon must stop")
        .unwrap()
        .unwrap();
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn busy_daemon_of_another_build_is_kept() {
    let data = data_dir("rebuild-busy");
    let cfg = with_build(&data, "old");
    let busy = cfg.busy.clone();
    let old = start(cfg, Arc::new(MemStore::default())).await;
    let work = busy.guard();
    let spawns = Arc::new(AtomicU32::new(0));
    let client = Client::connect_or_spawn_with(
        &data,
        "forge-ui",
        WAIT,
        Some("new"),
        spawner(&data, "new", Arc::clone(&spawns)),
    )
    .await
    .unwrap();
    assert_eq!(client.daemon_build(), Some("old"));
    assert!(client.daemon_busy());
    assert_eq!(spawns.load(Ordering::SeqCst), 0);
    client.ping().await.unwrap();
    assert!(!old.task.is_finished());
    drop((client, work));
    old.stop().await.unwrap();
}

#[tokio::test]
async fn daemon_with_its_own_window_still_open_is_kept() {
    let data = data_dir("rebuild-window");
    let old = start(with_build(&data, "old"), Arc::new(MemStore::default())).await;
    let spawns = Arc::new(AtomicU32::new(0));
    let old_window = Client::connect_or_spawn_with(
        &data,
        "forge-ui",
        WAIT,
        Some("old"),
        spawner(&data, "old", Arc::clone(&spawns)),
    )
    .await
    .unwrap();
    let new_window = Client::connect_or_spawn_with(
        &data,
        "forge-ui",
        WAIT,
        Some("new"),
        spawner(&data, "new", Arc::clone(&spawns)),
    )
    .await
    .unwrap();
    assert_eq!(new_window.daemon_build(), Some("old"));
    assert!(new_window.daemon_busy());
    assert_eq!(spawns.load(Ordering::SeqCst), 0);
    drop((old_window, new_window));
    old.stop().await.unwrap();
}

#[tokio::test]
async fn same_build_attaches_as_before() {
    let data = data_dir("rebuild-same");
    let old = start(with_build(&data, "same"), Arc::new(MemStore::default())).await;
    let spawns = Arc::new(AtomicU32::new(0));
    let client = Client::connect_or_spawn_with(
        &data,
        "forge-ui",
        WAIT,
        Some("same"),
        spawner(&data, "same", Arc::clone(&spawns)),
    )
    .await
    .unwrap();
    assert_eq!(client.daemon_build(), Some("same"));
    assert!(!client.daemon_busy());
    assert_eq!(spawns.load(Ordering::SeqCst), 0);
    assert_eq!(client.daemon_pid(), std::process::id());
    drop(client);
    old.stop().await.unwrap();
}
