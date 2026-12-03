//! Cross-process checks of `forge mcp-serve`: piped stdio carries JSON-RPC frames only,
//! EOF ends the process, and the hidden subcommand never attaches a console.
#![allow(clippy::expect_used)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

fn forge() -> &'static str {
    env!("CARGO_BIN_EXE_forge")
}

fn fresh_data_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("mcp-serve")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create data dir");
    dir
}

struct TestDaemon {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<Result<(), forge_daemon::DaemonError>>>,
}

impl TestDaemon {
    fn start(dir: &Path) -> Self {
        let data = forge_paths::DataDir::from_flag(dir).expect("data dir");
        let mut config = forge_daemon::DaemonConfig::new(data);
        config.idle_exit = None;
        let (stop, stop_rx) = tokio::sync::oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("mcp-test-daemon".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("daemon runtime");
                runtime.block_on(async move {
                    let store = forge_store::SqliteStore::open(&config.data.db_path())
                        .expect("open test store");
                    forge_daemon::serve(config, std::sync::Arc::new(store), async move {
                        let _ = stop_rx.await;
                    })
                    .await
                })
            })
            .expect("spawn daemon thread");
        let daemon = TestDaemon {
            stop: Some(stop),
            thread: Some(thread),
        };
        daemon.wait_ready(dir);
        daemon
    }

    fn wait_ready(&self, dir: &Path) {
        let data = forge_paths::DataDir::from_flag(dir).expect("data dir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("probe runtime");
        for _ in 0..200 {
            let ready = runtime.block_on(async {
                match forge_daemon::client::Client::connect(&data, "mcp-test-ready").await {
                    Ok(client) => {
                        drop(client);
                        true
                    }
                    Err(forge_daemon::client::ClientError::NotRunning) => false,
                    Err(err) => panic!("daemon readiness probe failed: {err}"),
                }
            });
            if ready {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("test daemon never became ready");
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .expect("daemon thread panicked")
                .expect("daemon failed");
        }
    }
}

fn wait_output(child: std::process::Child) -> Output {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    rx.recv_timeout(Duration::from_secs(20))
        .expect("forge mcp-serve did not exit after stdin closed")
        .expect("wait for forge mcp-serve")
}

#[test]
fn mcp_serve_exe_speaks_stdio_with_piped_handles_and_exits_on_eof() {
    let dir = fresh_data_dir("stdio");
    let _daemon = TestDaemon::start(&dir);
    let cap = "0123456789abcdef0123456789abcdef";
    let mut cmd = Command::new(forge());
    cmd.args(["mcp-serve", "--data-dir"])
        .arg(&dir)
        .args([
            "--cap",
            cap,
            "--tool-groups",
            "heads,index",
            "--max-wait-s",
            "55",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    forge_paths::os::hide_child_console(&mut cmd);
    let mut child = cmd.spawn().expect("spawn forge mcp-serve");
    let mut stdin = child.stdin.take().expect("piped stdin");
    stdin
        .write_all(
            br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}
"#,
        )
        .expect("write initialize");
    stdin
        .write_all(
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}
"#,
        )
        .expect("write initialized notification");
    stdin
        .write_all(
            br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}
"#,
        )
        .expect("write tools/list");
    drop(stdin);

    let out = wait_output(child);
    assert!(
        out.status.success(),
        "mcp-serve failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("stdout is utf-8");
    let lines = stdout.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 2, "stdout had non-frame output: {stdout:?}");
    let frames = lines
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).expect("stdout line is a JSON frame"))
        .collect::<Vec<_>>();
    assert_eq!(frames[0]["jsonrpc"], "2.0");
    assert_eq!(frames[0]["id"], 1);
    assert_eq!(frames[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(frames[1]["jsonrpc"], "2.0");
    assert_eq!(frames[1]["id"], 2);
    // This random cap is not minted by a lead turn, so the daemon may refuse Heads. The
    // stdio invariant is that the refusal arrives as one JSON-RPC frame, not text or a crash.
    assert!(frames[1].get("result").is_some() || frames[1].get("error").is_some());
}

#[test]
#[cfg(windows)]
fn mcp_serve_is_gui_subsystem_and_never_attaches() {
    let bytes = std::fs::read(forge()).expect("read built forge.exe");
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let pe = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    assert_eq!(&bytes[pe..pe + 4], b"PE\0\0", "not a PE file");
    assert_eq!(word(pe + 4 + 20 + 68), 2, "forge.exe is not WINDOWS_GUI");

    let main = include_str!("../src/main.rs");
    let arm = main
        .split("Command::McpServe")
        .nth(1)
        .expect("mcp-serve command arm");
    let arm = arm.split("        }").next().expect("end of command arm");
    assert!(
        !arm.contains("attach_parent_console_for_cli"),
        "mcp-serve must never attach to a console"
    );
}
