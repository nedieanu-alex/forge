//! M6 acceptance test: install through the daemon from a local fake release server, index a
//! fixture project with the scripted fake `codegraph` binary, edit a file, sync, and explore
//! the new symbol — the whole chain end to end. Nothing here touches the network beyond
//! loopback, and nothing installs outside the test's temp folder.
#![allow(clippy::expect_used, clippy::unwrap_used)]
// nextest runs every test in its own process, so mutating the process environment is safe
// here and is the only way to reach the daemon's hidden install test hook in-process.
#![allow(unsafe_code)]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use forge_core::index::{IndexCall, IndexKind, IndexPhase, IndexReply};
use forge_daemon::client::Client;
use forge_daemon::{DaemonConfig, serve};
use forge_paths::DataDir;
use forge_paths::os;
use forge_store::{SqliteStore, Store};
use tokio::sync::oneshot;

fn scratch_base() -> PathBuf {
    #[cfg(windows)]
    let root = PathBuf::from(r"G:\Forge\.tmp").join("forge-tests");
    #[cfg(not(windows))]
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("forge-tests");
    std::fs::create_dir_all(&root).expect("create scratch root");
    root
}

fn git(repo: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .arg("-c")
        .arg("user.name=Forge Test")
        .arg("-c")
        .arg("user.email=forge-test@localhost")
        .args(args);
    os::hide_child_console(&mut cmd);
    let out = cmd.output().expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// Minimal uncompressed zip writer, same layout as the forge-index installer tests: the
// installer's extractor accepts stored entries without a CRC check.
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn zip_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, body, mode) in entries {
        let offset = out.len() as u32;
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, body.len() as u32);
        push_u32(&mut out, body.len() as u32);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, body.len() as u32);
        push_u32(&mut central, body.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, mode << 16);
        push_u32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0);
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    use ring::digest;
    let digest = digest::digest(&digest::SHA256, bytes);
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Serve the archive bytes on loopback until the test ends.
fn fake_release_server(bytes: Vec<u8>) -> String {
    let listener =
        std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    std::thread::Builder::new()
        .name("fake-release-server".into())
        .spawn(move || {
            while let Ok((mut socket, _)) = listener.accept() {
                let mut buf = vec![0_u8; 8192];
                let _ = socket.read(&mut buf);
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\ncontent-type: application/octet-stream\r\nconnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = socket.write_all(head.as_bytes());
                let _ = socket.write_all(&bytes);
            }
        })
        .expect("spawn server");
    format!("http://127.0.0.1:{port}")
}

async fn wait_ready(data: &DataDir) {
    for _ in 0..200 {
        if Client::connect(data, "index-e2e-ready").await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("daemon never became ready");
}

async fn wait_phase_ready(client: &Client, what: &str) -> forge_core::index::IndexView {
    for _ in 0..400 {
        let reply = client
            .index(IndexCall::Status)
            .await
            .expect("status reply")
            .result
            .expect("status ok");
        let IndexReply::View { view } = reply else {
            panic!("wrong status reply");
        };
        if view
            .projects
            .iter()
            .any(|(_, phase)| matches!(phase, IndexPhase::Ready { .. }))
        {
            return view;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("index never became ready: {what}");
}

async fn explore(client: &Client, query: &str) -> String {
    let reply = client
        .index(IndexCall::Explore {
            query: forge_core::index::ExploreQuery::new(query).expect("query"),
        })
        .await
        .expect("explore reply")
        .result
        .expect("explore ok");
    let IndexReply::Explored { explored } = reply else {
        panic!("wrong explore reply");
    };
    explored.text
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn index_e2e_install_index_edit_explore() {
    // Fake release archive: the scripted fake binary under its real asset name.
    let helper = env!("CARGO_BIN_EXE_forge-test-codegraph");
    let binary = std::fs::read(helper).expect("read helper binary");
    let name = if cfg!(windows) {
        "codegraph.exe"
    } else {
        "codegraph"
    };
    let archive = zip_bytes(&[(name, &binary, 0o755)]);
    // The hidden install test hook retargets the daemon's download at the loopback server
    // and re-pins the archive digest; production never sets these.
    unsafe {
        std::env::set_var(
            "FORGE_INDEX_INSTALL_SOURCE",
            fake_release_server(archive.clone()),
        );
        std::env::set_var("FORGE_INDEX_INSTALL_SHA256", sha256_hex(&archive));
        std::env::set_var("FORGE_INDEX_INSTALL_SIZE", archive.len().to_string());
    }

    let case = scratch_base().join(format!("index-e2e-{}", std::process::id()));
    let root = case.join("repo");
    std::fs::create_dir_all(&root).expect("create project root");
    git(&root, &["init", "-b", "main"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    std::fs::write(root.join("lib.rs"), "fn alpha_symbol() {}\n").expect("write lib");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);

    let data = DataDir::from_flag(&case.join("data")).expect("data dir");
    let store: Arc<dyn Store> = Arc::new(SqliteStore::open(&data.db_path()).expect("open store"));
    let mut config = DaemonConfig::new(data.clone());
    config.idle_exit = None;
    let (stop, stop_rx) = oneshot::channel();
    let task = tokio::spawn(serve(config, store, async move {
        let _ = stop_rx.await;
    }));
    wait_ready(&data).await;
    let client = Client::connect(&data, "index-e2e-ui")
        .await
        .expect("connect");
    let (project, _) = client.open_project(&root).await.expect("open project");

    // Install through the daemon into the test-chosen folder.
    let dest = case.join("chosen-tools");
    let planned = client
        .index(IndexCall::InstallPlan { dest: dest.clone() })
        .await
        .expect("plan reply")
        .result
        .expect("plan ok");
    let IndexReply::Plan { plan } = planned else {
        panic!("wrong plan reply");
    };
    let installed = client
        .index(IndexCall::Install {
            dest: dest.clone(),
            version: plan.version,
            c_confirmed: false,
        })
        .await
        .expect("install reply")
        .result
        .expect("install through the daemon failed");
    let IndexReply::Installed { view } = installed else {
        panic!("wrong install reply");
    };
    assert_eq!(view.backend, IndexKind::CodeGraph);
    assert!(
        dest.join("codegraph-1.6.7").is_dir(),
        "the archive extracted into the chosen folder only"
    );

    // The backend swap reconciles the open project: a build runs and the index turns ready.
    let view = wait_phase_ready(&client, "initial build").await;
    let (_, phase) = view
        .projects
        .iter()
        .find(|(id, _)| *id == project.id)
        .expect("project phase");
    let IndexPhase::Ready { files, symbols, .. } = phase else {
        panic!("expected ready, got {phase:?}");
    };
    assert!(
        *files >= 1 && *symbols >= 1,
        "files {files} symbols {symbols}"
    );
    assert!(
        explore(&client, "alpha_symbol")
            .await
            .contains("alpha_symbol"),
        "explore finds the initial symbol"
    );

    // Edit, sync, explore: the new symbol is visible without a rebuild.
    std::fs::write(
        root.join("lib.rs"),
        "fn alpha_symbol() {}\nfn beta_symbol() {}\n",
    )
    .expect("edit lib");
    client
        .index(IndexCall::Refresh {
            project: project.id,
            full: false,
        })
        .await
        .expect("refresh reply")
        .result
        .expect("refresh ok");
    let mut found = false;
    for _ in 0..400 {
        if explore(&client, "beta_symbol")
            .await
            .contains("beta_symbol")
        {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(found, "explore after edit and sync returns the new symbol");

    let log = root.join(".codegraph").join("invocations.log");
    let log = std::fs::read_to_string(&log).expect("invocations log");
    assert!(log.contains("init") || log.contains("index"), "{log}");
    assert!(log.contains("sync"), "{log}");
    assert!(log.contains("explore"), "{log}");
    assert!(
        log.lines().all(|line| line.contains("telemetry=\"0\"")),
        "every invocation ran with telemetry off: {log}"
    );

    drop(client);
    let _ = stop.send(());
    task.await
        .expect("daemon task panicked")
        .expect("daemon failed");
}
