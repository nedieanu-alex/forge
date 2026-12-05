#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::harness::{Harness, Recorder, code, project_root};
use common::{config, data_dir, start};
use forge_core::agent::AgentMode;
use forge_core::hydra::McpCap;
use forge_core::ipc_term::{TermId, TermKind, TermSize, TermSpec};
use forge_core::surface::SurfaceErrorCode;
use forge_daemon::client::Client;
use forge_store::{SqliteStore, Store};
use serde_json::{Value, json};

const SHELL: &str = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };

#[cfg(windows)]
const FAILING: &str = "echo building & echo error: boom 1>&2 & exit /b 3";
#[cfg(not(windows))]
const FAILING: &str = "echo building; echo 'error: boom' >&2; exit 3";

struct Terms {
    h: Harness,
    root: PathBuf,
}

async fn terms(name: &str) -> Terms {
    let data = data_dir(&format!("surface-term-{name}"));
    let store = Arc::new(SqliteStore::open(&data.db_path()).expect("sqlite store"));
    store.kv_set("terminal.shell", SHELL).expect("shell");
    let driver = Arc::new(Recorder::default());
    let mut cfg = config(&data);
    cfg.turn_driver = Some(driver.clone());
    let daemon = start(cfg, store).await;
    let client = Client::connect(&daemon.data, "surface-term").await.unwrap();
    let root = project_root(&format!("term-{name}"));
    let (project, _) = client.open_project(&root).await.unwrap();
    let session = client.create_session(project.id).await.unwrap();
    Terms {
        h: Harness {
            daemon,
            client,
            driver,
            project: project.id,
            session: session.session.id,
        },
        root,
    }
}

async fn answer_probe(client: &Client, id: TermId) {
    #[cfg(windows)]
    {
        for _ in 0..400 {
            let (_, data) = client.term_snapshot(id).await.unwrap();
            if data.windows(4).any(|w| w == b"\x1b[6n") {
                client.term_input(id, b"\x1b[1;1R".to_vec()).await.unwrap();
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("no ConPTY cursor query from terminal {}", id.0);
    }
    #[cfg(not(windows))]
    {
        let _ = (client, id);
    }
}

fn term_id(out: &Value) -> TermId {
    TermId(out["data"]["terminal"].as_u64().unwrap())
}

async fn output_with(h: &Harness, cap: Option<&McpCap>, id: TermId, grep: &str) -> Value {
    let mut last = Value::Null;
    for _ in 0..200 {
        let out = h
            .read(
                cap,
                "terminal.output",
                json!({"terminal": id.0, "grep": grep}),
            )
            .await
            .unwrap();
        if out["data"]["matching"].as_u64().unwrap() > 0 {
            return out;
        }
        last = out;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no line with {grep:?} in terminal {}: {last}", id.0);
}

fn user_shell(t: &Terms) -> TermSpec {
    TermSpec {
        project: t.h.project,
        cwd: t.root.clone(),
        kind: TermKind::Shell,
        size: TermSize { cols: 80, rows: 24 },
        command: None,
        opened_by: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_runs_a_command_waits_for_exit_and_reads_the_last_error_line() {
    let t = terms("run").await;
    let h = &t.h;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let waiter = Client::connect(&h.daemon.data, "surface-term-wait")
        .await
        .unwrap();

    let waiting = async {
        waiter
            .wait(
                Some(cap.clone()),
                vec!["terminal.exited".to_owned()],
                None,
                30,
            )
            .await
            .unwrap()
            .unwrap()
    };
    let running = async {
        let out = h
            .act(Some(&cap), "terminal.run", json!({"command": FAILING}))
            .await
            .unwrap();
        let id = term_id(&out);
        answer_probe(&h.client, id).await;
        (out, id)
    };
    let (exited, (started, id)) = tokio::join!(waiting, running);

    let first = started["text"].as_str().unwrap().lines().next().unwrap();
    assert!(
        first.starts_with(&format!("terminal #{} running \"", id.0)),
        "{started}"
    );
    assert!(
        first.ends_with("\" in the project folder, where the user can see it"),
        "{started}"
    );
    assert_eq!(
        exited.lines,
        [format!("terminal #{} exited · code 3", id.0)],
        "{exited:?}"
    );
    let out = output_with(h, Some(&cap), id, "error").await;
    assert_eq!(out["data"]["lines"], json!(["error: boom"]), "{out}");
    println!("sample\n{}", out["text"].as_str().unwrap());

    let listed = h.read(Some(&cap), "terminals", json!({})).await.unwrap();
    assert!(
        listed["text"]
            .as_str()
            .unwrap()
            .contains(&format!("#{} task · exited 3 · opened by you", id.0)),
        "{listed}"
    );
    let info = h.client.term_state(id).await.unwrap();
    assert_eq!(info.opened_by, Some(h.session));
    assert_eq!(info.kind, TermKind::Task);
    assert_eq!(
        (info.size.cols, info.size.rows),
        (120, 40),
        "agent terminals open at 120x40"
    );
    h.client.term_close(id).await.unwrap();
    t.h.finish(&[held]).await;
}

#[cfg(windows)]
fn link_dir(target: &std::path::Path, link: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .creation_flags(0x0800_0000)
        .args(["/c", "mklink", "/J"])
        .arg(link.to_string_lossy().replace('/', "\\"))
        .arg(target.to_string_lossy().replace('/', "\\"))
        .output()
        .map_err(|err| err.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

#[cfg(unix)]
fn link_dir(target: &std::path::Path, link: &std::path::Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, link).map_err(|err| err.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_terminal_cwd_through_a_link_or_missing_folder_is_refused() {
    let t = terms("link").await;
    let h = &t.h;
    let outside = project_root("term-link-outside");
    let link = t.root.join("escape");
    if let Err(reason) = link_dir(&outside, &link) {
        println!("skipped: cannot create a directory link here: {reason}");
        t.h.finish(&[]).await;
        return;
    }
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let linked = h
        .act(
            Some(&cap),
            "terminal.run",
            json!({"command": FAILING, "cwd": "escape"}),
        )
        .await;
    let err = linked.expect_err("a link out of the project is refused");
    assert!(err.message.contains("outside the project"), "{err:?}");

    let missing = h
        .act(
            Some(&cap),
            "terminal.run",
            json!({"command": FAILING, "cwd": "no-such-folder"}),
        )
        .await;
    let err = missing.expect_err("a missing folder is refused");
    assert!(err.message.contains("does not exist"), "{err:?}");

    std::fs::create_dir_all(t.root.join("inside")).unwrap();
    let inside = h
        .act(
            Some(&cap),
            "terminal.run",
            json!({"command": FAILING, "cwd": "inside"}),
        )
        .await
        .expect("a real folder inside the project is allowed");
    h.client.term_close(term_id(&inside)).await.unwrap();

    let user = h
        .client
        .term_open(TermSpec {
            cwd: outside.clone(),
            ..user_shell(&t)
        })
        .await
        .expect("the user's own terminal is not confined");
    h.client.term_close(user.id).await.unwrap();
    t.h.finish(&[held]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_reads_the_users_terminal_but_cannot_type_into_it() {
    let t = terms("user").await;
    let h = &t.h;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let user = h.client.term_open(user_shell(&t)).await.unwrap();
    answer_probe(&h.client, user.id).await;
    let typed = if cfg!(windows) { "\r" } else { "\n" };
    h.client
        .term_input(
            user.id,
            format!("echo USER_PRINTED_THIS{typed}").into_bytes(),
        )
        .await
        .unwrap();

    let listed = h.read(Some(&cap), "terminals", json!({})).await.unwrap();
    assert!(
        listed["text"]
            .as_str()
            .unwrap()
            .contains(&format!("#{} shell", user.id.0)),
        "{listed}"
    );
    assert!(
        listed["text"].as_str().unwrap().contains("the user's"),
        "{listed}"
    );
    let seen = output_with(h, Some(&cap), user.id, "USER_PRINTED_THIS").await;
    assert!(
        seen["text"].as_str().unwrap().contains("USER_PRINTED_THIS"),
        "{seen}"
    );
    let state = h
        .read(Some(&cap), "terminal", json!({"terminal": user.id.0}))
        .await
        .unwrap();
    assert_eq!(state["data"]["opened_by"], Value::Null, "{state}");

    let typing = h
        .act(
            Some(&cap),
            "terminal.input",
            json!({"terminal": user.id.0, "text": "rm -rf /", "enter": true}),
        )
        .await
        .unwrap_err();
    assert_eq!(typing.code, SurfaceErrorCode::NotAllowed);
    assert!(
        typing
            .message
            .contains("is the user's; you may read it, not type into it or close it"),
        "{typing:?}"
    );
    let closing = h
        .act(Some(&cap), "terminal.close", json!({"terminal": user.id.0}))
        .await;
    assert_eq!(code(closing), SurfaceErrorCode::NotAllowed);
    assert!(h.client.term_state(user.id).await.unwrap().exit.is_none());

    let own = h.act(Some(&cap), "terminal.open", json!({})).await.unwrap();
    let own_id = term_id(&own);
    answer_probe(&h.client, own_id).await;
    h.act(
        Some(&cap),
        "terminal.input",
        json!({"terminal": own_id.0, "text": "echo MINE_TO_TYPE_IN", "enter": true}),
    )
    .await
    .unwrap();
    output_with(h, Some(&cap), own_id, "MINE_TO_TYPE_IN").await;
    h.act(Some(&cap), "terminal.close", json!({"terminal": own_id.0}))
        .await
        .unwrap();
    h.client.term_close(user.id).await.unwrap();
    t.h.finish(&[held]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cwd_outside_the_project_is_refused() {
    let t = terms("cwd").await;
    let h = &t.h;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let outside = if cfg!(windows) { "C:\\Windows" } else { "/etc" };
    for cwd in ["..", "sub/../..", outside] {
        let refused = h
            .act(
                Some(&cap),
                "terminal.run",
                json!({"command": "echo hi", "cwd": cwd}),
            )
            .await;
        assert_eq!(code(refused), SurfaceErrorCode::NotAllowed, "{cwd}");
    }
    let shell = h
        .act(Some(&cap), "terminal.open", json!({"cwd": ".."}))
        .await;
    assert_eq!(code(shell), SurfaceErrorCode::NotAllowed);
    assert!(h.client.term_list(h.project).await.unwrap().is_empty());

    std::fs::create_dir_all(t.root.join("sub")).unwrap();
    let inside = h
        .act(Some(&cap), "terminal.open", json!({"cwd": "sub"}))
        .await
        .unwrap();
    let id = term_id(&inside);
    let info = h.client.term_state(id).await.unwrap();
    assert!(info.cwd.ends_with("sub"), "{:?}", info.cwd);
    h.client.term_close(id).await.unwrap();
    t.h.finish(&[held]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminal_errors_teach() {
    let t = terms("errors").await;
    let h = &t.h;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let user = h.client.term_open(user_shell(&t)).await.unwrap();
    let mut texts = Vec::new();
    let mut push = |label: &str, result: Result<Value, forge_core::surface::SurfaceError>| {
        let text = match result {
            Ok(value) => format!("ok {}", value["text"].as_str().unwrap_or_default()),
            Err(err) => err.to_text(),
        };
        texts.push(format!("{label}\n{text}"));
    };
    push(
        "type into the user's terminal",
        h.act(
            Some(&cap),
            "terminal.input",
            json!({"terminal": user.id.0, "text": "ls"}),
        )
        .await,
    );
    push(
        "close the user's terminal",
        h.act(Some(&cap), "terminal.close", json!({"terminal": user.id.0}))
            .await,
    );
    push(
        "output of a terminal that does not exist",
        h.read(Some(&cap), "terminal.output", json!({"terminal": 99}))
            .await,
    );
    push(
        "state of a terminal that does not exist",
        h.read(Some(&cap), "terminal", json!({"terminal": 99}))
            .await,
    );
    push(
        "type into a terminal that does not exist",
        h.act(
            Some(&cap),
            "terminal.input",
            json!({"terminal": 99, "text": "ls"}),
        )
        .await,
    );
    push(
        "cwd outside the project",
        h.act(
            Some(&cap),
            "terminal.run",
            json!({"command": "ls", "cwd": "../other"}),
        )
        .await,
    );
    push(
        "empty command",
        h.act(Some(&cap), "terminal.run", json!({"command": "  "}))
            .await,
    );
    push(
        "missing command",
        h.act(Some(&cap), "terminal.run", json!({})).await,
    );
    push(
        "too many lines",
        h.read(
            Some(&cap),
            "terminal.output",
            json!({"terminal": user.id.0, "lines": 5000}),
        )
        .await,
    );
    push(
        "nothing to type",
        h.act(
            Some(&cap),
            "terminal.input",
            json!({"terminal": user.id.0, "text": ""}),
        )
        .await,
    );
    insta::assert_snapshot!(texts.join("\n---\n"));
    h.client.term_close(user.id).await.unwrap();
    t.h.finish(&[held]).await;
}
