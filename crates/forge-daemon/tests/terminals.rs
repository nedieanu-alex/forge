//! PTY integration tests for the daemon-owned terminal service.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use forge_core::ProjectId;
use forge_core::ipc_term::{TermId, TermKind, TermSize, TermSpec};
use forge_daemon::BusyCounter;
use forge_daemon::client::Client;
use forge_daemon::hub::EventHub;
use forge_daemon::terminals::Terminals;

fn project(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let root = common::scratch_base().join(format!(
        "term-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("project");
    root
}

struct SpinnerPool {
    stop: Arc<AtomicU32>,
    handles: Vec<std::thread::JoinHandle<()>>,
}

impl SpinnerPool {
    fn start(count: usize) -> Self {
        let stop = Arc::new(AtomicU32::new(0));
        let handles = (0..count)
            .map(|_| {
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    while stop.load(Ordering::SeqCst) == 0 {
                        std::hint::spin_loop();
                    }
                })
            })
            .collect();
        Self { stop, handles }
    }
}

impl Drop for SpinnerPool {
    fn drop(&mut self) {
        self.stop.store(1, Ordering::SeqCst);
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn service() -> (Terminals, BusyCounter) {
    let store: Arc<dyn forge_store::Store> = Arc::new(common::MemStore::default());
    let hub = Arc::new(EventHub::new(store, 16));
    let busy = BusyCounter::new();
    (Terminals::new(busy.clone(), hub), busy)
}

fn spec(root: &Path, command: Option<String>) -> TermSpec {
    TermSpec {
        project: ProjectId(1),
        cwd: root.to_path_buf(),
        kind: TermKind::Shell,
        size: TermSize { cols: 80, rows: 24 },
        command,
        opened_by: None,
    }
}

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn wait_for_file(path: &Path, what: &str, terminals: &Terminals, id: TermId) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if path.is_file() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let snapshot = terminals.snapshot(id).expect("snapshot");
    panic!(
        "timed out waiting for {what}; terminal output was:
{}",
        String::from_utf8_lossy(&snapshot.data)
    );
}

async fn wait_for_text(terminals: &Terminals, id: TermId, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut text = String::new();
    while Instant::now() < deadline {
        let snapshot = terminals.snapshot(id).expect("snapshot");
        text = String::from_utf8_lossy(&snapshot.data).into_owned();
        if text.contains(needle) {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "timed out waiting for {needle}; snapshot was:
{text}"
    );
}

async fn answer_conpty_probe(terminals: &Terminals, id: TermId) {
    #[cfg(windows)]
    {
        wait_until("ConPTY cursor query", || {
            terminals
                .snapshot(id)
                .expect("snapshot")
                .data
                .windows(4)
                .any(|w| w == b"[6n")
        })
        .await;
        terminals.input(id, b"[1;1R").expect("answer query");
    }
    #[cfg(not(windows))]
    {
        let _ = (terminals, id);
    }
}

fn newline() -> &'static str {
    if cfg!(windows) { "\r" } else { "\n" }
}

fn long_child_command(pid_file: &Path, seconds: u32) -> String {
    let probe = env!("CARGO_BIN_EXE_forge-term-console-probe");
    format!("{probe} --sleep {} {seconds}", pid_file.display())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn echo_roundtrip_through_pty() {
    let root = project("echo");
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let term = terminals
        .open(spec(&root, None), shell)
        .expect("open terminal");
    answer_conpty_probe(&terminals, term.id).await;
    terminals
        .input(
            term.id,
            format!("echo FORGE_PTY_ECHO{}", newline()).as_bytes(),
        )
        .expect("write input");
    let output = wait_for_text(&terminals, term.id, "FORGE_PTY_ECHO").await;
    assert!(output.contains("FORGE_PTY_ECHO"), "{output}");
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scrollback_survives_ui_reconnect() {
    let root = project("scrollback");
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let term = terminals
        .open(spec(&root, None), shell)
        .expect("open terminal");
    answer_conpty_probe(&terminals, term.id).await;
    terminals
        .input(
            term.id,
            format!("echo SCROLLBACK_KEPT{}", newline()).as_bytes(),
        )
        .expect("write input");
    wait_for_text(&terminals, term.id, "SCROLLBACK_KEPT").await;

    let first = terminals.subscribe(term.id).expect("first subscribe");
    let first_text = String::from_utf8_lossy(&first.snapshot.data);
    assert!(first_text.contains("SCROLLBACK_KEPT"), "{first_text}");
    drop(first.receiver);

    let second = terminals.subscribe(term.id).expect("second subscribe");
    let second_text = String::from_utf8_lossy(&second.snapshot.data);
    assert!(second_text.contains("SCROLLBACK_KEPT"), "{second_text}");
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_kills_process_tree() {
    let root = project("close-tree");
    let pid_file = root.join("child.pid");
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let term = terminals
        .open(spec(&root, Some(long_child_command(&pid_file, 30))), shell)
        .expect("open command");
    answer_conpty_probe(&terminals, term.id).await;
    wait_for_file(&pid_file, "child pid file", &terminals, term.id).await;
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("pid file")
        .trim()
        .parse()
        .expect("pid");
    assert!(forge_paths::os::process_alive(pid));

    terminals.close(term.id).expect("close");
    wait_until("child process exit", || {
        !forge_paths::os::process_alive(pid)
    })
    .await;
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pty_grandchild_spawned_immediately_is_killed_on_close() {
    let shell = env!("CARGO_BIN_EXE_forge-term-grandchild-shell");
    let (terminals, _busy) = service();
    for round in 0..12 {
        let root = project(&format!("grandchild-{round}"));
        let pid_file = root.join("grandchild.pid");
        let spinners = SpinnerPool::start(2);
        let term = terminals
            .open(spec(&root, None), Some(shell))
            .expect("open grandchild shell");
        drop(spinners);
        answer_conpty_probe(&terminals, term.id).await;
        wait_for_file(&pid_file, "grandchild pid file", &terminals, term.id).await;
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("pid file")
            .trim()
            .parse()
            .expect("pid");
        terminals.close(term.id).expect("close");
        wait_until("grandchild process exit", || {
            !forge_paths::os::process_alive(pid)
        })
        .await;
    }
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_shell_does_not_block_daemon_idle_exit() {
    let root = project("idle");
    let (terminals, busy) = service();
    let term = terminals
        .open(spec(&root, None), None)
        .expect("open terminal");
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(busy.count(), 0);
    assert!(!terminals.state(term.id).expect("state").running);
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn running_command_holds_busy_counter() {
    let root = project("busy");
    let pid_file = root.join("child.pid");
    let (terminals, busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let term = terminals
        .open(spec(&root, Some(long_child_command(&pid_file, 2))), shell)
        .expect("open command");
    answer_conpty_probe(&terminals, term.id).await;
    wait_until("busy guard", || busy.count() == 1).await;
    assert!(terminals.state(term.id).expect("state").running);
    wait_until("command exit releases busy guard", || busy.count() == 0).await;
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_command_runs() {
    let root = project("task-command");
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let command = "echo TASK_COMMAND_RAN".to_owned();
    let term = terminals
        .open(spec(&root, Some(command)), shell)
        .expect("open command");
    answer_conpty_probe(&terminals, term.id).await;
    let output = wait_for_text(&terminals, term.id, "TASK_COMMAND_RAN").await;
    println!(
        "task output
{output}"
    );
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_client_methods_round_trip_over_ipc() {
    let data = common::data_dir("term-ipc");
    let store: Arc<dyn forge_store::Store> = Arc::new(common::MemStore::default());
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    store
        .kv_set("terminal.shell", shell)
        .expect("shell setting");
    let running = common::start(common::config(&data), store).await;
    let mut client = Client::connect(&data, "terminal-ipc-test")
        .await
        .expect("connect");
    let root = project("ipc-roundtrip");
    let term = client
        .term_open(spec(&root, None))
        .await
        .expect("open over ipc");
    let (_sub, _seq, initial) = client
        .term_subscribe(term.id)
        .await
        .expect("subscribe over ipc");
    let mut output = initial;

    let roundtrip = tokio::time::timeout(Duration::from_secs(8), async {
        let mut answered = false;
        let mut sent = false;
        loop {
            let (_, message) = client.next_term_event().await.expect("terminal stream");
            let forge_daemon::client::TermStream::Data { data, .. } = message else {
                continue;
            };
            output.extend(data);
            if !answered && output.windows(4).any(|w| w == b"\x1b[6n") {
                client
                    .term_input(term.id, b"\x1b[1;1R".to_vec())
                    .await
                    .expect("answer cursor query");
                answered = true;
            }
            if answered && !sent {
                client
                    .term_input(
                        term.id,
                        format!("echo IPC_ECHO_HI{}", newline()).into_bytes(),
                    )
                    .await
                    .expect("write echo");
                sent = true;
            }
            let text = String::from_utf8_lossy(&output);
            if text.matches("IPC_ECHO_HI").count() >= 2 {
                break;
            }
        }
    })
    .await;
    assert!(roundtrip.is_ok(), "terminal IPC echo timed out");
    client.term_close(term.id).await.expect("close over ipc");
    assert!(
        client
            .term_list(term.project)
            .await
            .expect("list over ipc")
            .is_empty()
    );
    drop(client);
    running.stop().await.expect("daemon stop");
}

#[tokio::test(flavor = "current_thread")]
async fn term_open_does_not_block_other_requests() {
    let data = common::data_dir("term-open-nonblocking");
    let store: Arc<dyn forge_store::Store> = Arc::new(common::MemStore::default());
    let shell = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };
    store
        .kv_set("terminal.shell", shell)
        .expect("shell setting");
    let running = common::start(common::config(&data), store).await;
    let opener = Client::connect(&data, "terminal-opener")
        .await
        .expect("connect opener");
    let pinger = Client::connect(&data, "terminal-pinger")
        .await
        .expect("connect pinger");
    let root = project("open-nonblocking");
    let watch_root = root.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if watch_root.join(".forge").join("tmp").is_dir() {
                let _ = started_tx.send(true);
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = started_tx.send(false);
    });

    forge_daemon::set_terminal_blocking_test_delay(Some(Duration::from_millis(300)));
    let open_root = root.clone();
    let open_task = tokio::spawn(async move { opener.term_open(spec(&open_root, None)).await });
    let started = tokio::time::timeout(Duration::from_secs(5), started_rx)
        .await
        .expect("open start watch timed out")
        .expect("open start watch dropped");
    assert!(started, "terminal open never created the project fence");
    tokio::time::timeout(Duration::from_secs(2), pinger.ping())
        .await
        .expect("ping timed out while terminal open was running")
        .expect("ping failed");
    assert!(
        !open_task.is_finished(),
        "ping was answered only after the blocking terminal open finished"
    );
    let term = tokio::time::timeout(Duration::from_secs(5), open_task)
        .await
        .expect("terminal open timed out")
        .expect("open task panicked")
        .expect("open terminal");
    forge_daemon::set_terminal_blocking_test_delay(None);
    pinger.term_close(term.id).await.expect("close terminal");
    drop(pinger);
    running.stop().await.expect("daemon stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pty_spawns_shell_without_console_window() {
    let root = project("console");
    let out = root.join("console-state.txt");
    let probe = env!("CARGO_BIN_EXE_forge-term-console-probe");
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) {
        Some("cmd.exe")
    } else {
        Some("/bin/sh")
    };
    let command = format!("{probe} {}", out.display());
    let term = terminals
        .open(spec(&root, Some(command)), shell)
        .expect("open command");
    answer_conpty_probe(&terminals, term.id).await;
    wait_for_file(&out, "console probe output", &terminals, term.id).await;
    let state = std::fs::read_to_string(&out).expect("console state");
    assert!(
        state == "absent" || state == "hidden",
        "console was {state}"
    );
    terminals.close(term.id).expect("close");
    terminals.close_all();
}

fn write_cargo_fixture(root: &Path) {
    std::fs::write(
        root.join("Cargo.toml"),
        r#"[package]
name = "pty-colour-fixture"
version = "0.1.0"
edition = "2021"

[workspace]
"#,
    )
    .expect("fixture manifest");
    std::fs::create_dir_all(root.join("src")).expect("fixture src");
    std::fs::write(root.join("src").join("main.rs"), "fn main() {}\n").expect("fixture source");
}

fn escaped_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| match byte {
            0x1b => "<ESC>".to_owned(),
            b'\\' => "\\".to_owned(),
            b'\r' => "<CR>".to_owned(),
            b'\n' => "<LF>\n".to_owned(),
            0x20..=0x7e => char::from(*byte).to_string(),
            _ => format!("<{byte:02x}>"),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cargo_build_output_has_colours() {
    if std::env::var_os("FORGE_TEST_INHERITED_NO_COLOR").is_none() {
        let exe = std::env::current_exe().expect("test executable");
        let output = std::process::Command::new(exe)
            .arg("cargo_build_output_has_colours")
            .arg("--exact")
            .arg("--nocapture")
            .env("NO_COLOR", "1")
            .env("FORGE_TEST_INHERITED_NO_COLOR", "1")
            .output()
            .expect("spawn no-colour test child");
        assert!(
            output.status.success(),
            "terminal child with inherited NO_COLOR failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let root = project("cargo-colours");
    write_cargo_fixture(&root);
    let (terminals, _busy) = service();
    let shell = if cfg!(windows) { None } else { Some("/bin/sh") };
    let term = terminals
        .open(spec(&root, None), shell)
        .expect("open terminal");
    answer_conpty_probe(&terminals, term.id).await;
    terminals
        .input(
            term.id,
            format!("cargo build --offline{}", newline()).as_bytes(),
        )
        .expect("type cargo build");
    wait_for_text(&terminals, term.id, "Finished").await;
    let snapshot = terminals.snapshot(term.id).expect("snapshot");
    println!("raw PTY bytes:\n{}", escaped_bytes(&snapshot.data));
    terminals.close(term.id).expect("close");
    terminals.close_all();

    let mut model = forge_term::TermModel::new(forge_term::TermSize::new(80, 24), 200);
    model.feed(&snapshot.data);
    let rows = model.visible_rows();
    let green_status = rows.iter().flat_map(|row| &row.runs).any(|run| {
        (run.text.contains("Compiling") || run.text.contains("Finished"))
            && matches!(
                run.style.fg,
                Some(forge_term::TermColor::Ansi(2 | 10))
                    | Some(forge_term::TermColor::Indexed(2 | 10))
            )
    });
    assert!(
        green_status,
        "cargo status text was not green in the terminal model; raw PTY bytes:
{}",
        escaped_bytes(&snapshot.data)
    );
}
