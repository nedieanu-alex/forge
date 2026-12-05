#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::harness::{Harness, code, harness, project_root, turn};
use forge_core::SessionId;
use forge_core::agent::{AgentMode, TurnId};
use forge_core::hydra::McpCap;
use forge_core::surface::{SurfaceError, SurfaceErrorCode};
use serde_json::{Value, json};

fn text(value: &Value) -> String {
    value["text"].as_str().unwrap().to_owned()
}

fn teach(result: Result<Value, SurfaceError>) -> String {
    match result {
        Ok(value) => format!("ok: {}", text(&value)),
        Err(err) => err.to_text(),
    }
}

async fn second_session(h: &Harness) -> SessionId {
    h.client.create_session(h.project).await.unwrap().session.id
}

async fn transcript_until(h: &Harness, cap: &McpCap, session: SessionId, word: &str) -> String {
    for _ in 0..100 {
        let read = h
            .read(
                Some(cap),
                "session.transcript",
                json!({"session": session.0}),
            )
            .await
            .unwrap();
        if text(&read).contains(word) {
            return text(&read);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("transcript of session #{} never said {word}", session.0);
}

async fn until_idle(h: &Harness, session: SessionId) {
    for _ in 0..100 {
        let rows = h.client.list_sessions(h.project).await.unwrap();
        let row = rows.iter().find(|row| row.session.id == session).unwrap();
        if row.status == forge_core::agent::SessionStatus::Idle {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("session #{} kept running", session.0);
}

#[tokio::test]
async fn agent_sends_to_a_session_waits_and_reads_its_transcript() {
    let h = harness("sessions-send").await;
    let other = second_session(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let sent = h
        .act(
            Some(&cap),
            "session.send",
            json!({"session": other.0, "text": "hold: run the tests"}),
        )
        .await
        .unwrap();
    let started = TurnId(sent["data"]["turn"].as_i64().unwrap());
    assert!(
        text(&sent).starts_with(&format!(
            "sent to session #{} · turn #{} started\nwatch: ",
            other.0, started.0
        )),
        "{}",
        text(&sent)
    );
    let prompt = h
        .driver
        .requests
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .prompt
        .clone();
    assert!(
        prompt.contains(&format!(
            "[from session #{}] hold: run the tests",
            h.session.0
        )),
        "{prompt}"
    );

    let again = h
        .act(
            Some(&cap),
            "session.send",
            json!({"session": other.0, "text": "and again"}),
        )
        .await;
    assert_eq!(code(again), SurfaceErrorCode::Busy);

    let (waited, ()) = tokio::join!(
        h.wait(Some(&cap), &["session.turn.ended"], Some(other), 10),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            h.client.interrupt_turn(started).await.unwrap();
        }
    );
    let waited = waited.unwrap();
    assert!(!waited.timed_out);
    assert_eq!(
        waited.lines,
        [format!(
            "session #{} turn #{} ended · interrupted",
            other.0, started.0
        )]
    );

    let transcript = transcript_until(&h, &cap, other, "interrupted").await;
    let lines: Vec<&str> = transcript.lines().collect();
    assert!(
        lines[0].starts_with(&format!("session #{} \"", other.0))
            && lines[0].contains("\" · 1 turns · showing 1 · rev "),
        "{transcript}"
    );
    assert_eq!(lines[1], "turn 1 · build · claude · interrupted");
    assert_eq!(
        lines[2],
        format!("  you: [from session #{}] hold: run the tests", h.session.0)
    );
    assert_eq!(lines[3], "  answer: (none)");
    assert_eq!(lines.len(), 4, "{transcript}");

    let own = h
        .read(Some(&cap), "session.transcript", json!({}))
        .await
        .unwrap();
    assert!(
        text(&own).contains("you: hold the turn open"),
        "{}",
        text(&own)
    );
    h.finish(&[held]).await;
}

#[tokio::test]
async fn rename_and_interrupt_through_tools() {
    let h = harness("sessions-rename").await;
    let other = second_session(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let renamed = h
        .act(
            Some(&cap),
            "session.update",
            json!({"session": other.0, "title": "Tab strip"}),
        )
        .await
        .unwrap();
    assert_eq!(
        text(&renamed),
        format!("renamed session #{} to \"Tab strip\"", other.0)
    );
    let own = h
        .act(Some(&cap), "session.update", json!({"title": "Lead"}))
        .await
        .unwrap();
    assert_eq!(
        text(&own),
        format!("renamed session #{} to \"Lead\"", h.session.0)
    );
    let rows = h.client.list_sessions(h.project).await.unwrap();
    let title = |id: SessionId| {
        rows.iter()
            .find(|row| row.session.id == id)
            .map(|row| row.session.title.clone())
    };
    assert_eq!(title(other).as_deref(), Some("Tab strip"));
    assert_eq!(title(h.session).as_deref(), Some("Lead"));

    h.client
        .start_turn(turn(other, AgentMode::Build, "hold for the interrupt"))
        .await
        .unwrap();
    let stopped = h
        .act(Some(&cap), "session.interrupt", json!({"session": other.0}))
        .await
        .unwrap();
    assert!(text(&stopped).starts_with(&format!("asked the turn of session #{} to stop", other.0)));
    until_idle(&h, other).await;
    let transcript = transcript_until(&h, &cap, other, "interrupted").await;
    assert!(
        transcript.contains("turn 1 · build · claude · interrupted"),
        "{transcript}"
    );
    let idle = h
        .act(Some(&cap), "session.interrupt", json!({"session": other.0}))
        .await;
    assert_eq!(code(idle), SurfaceErrorCode::NotFound);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn delete_and_rewind_need_approval_for_agents_and_work_for_people() {
    let h = harness("sessions-delete").await;
    let other = second_session(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    for (action, input) in [
        ("session.delete", json!({"session": other.0})),
        (
            "session.rewind",
            json!({"session": other.0, "checkpoint": 0}),
        ),
    ] {
        let err = h.act(Some(&cap), action, input).await.unwrap_err();
        assert_eq!(err.code, SurfaceErrorCode::NeedsApproval, "{action}");
        assert!(
            err.next
                .as_deref()
                .is_some_and(|next| next.starts_with("the user can do this in")),
            "{action}: {err:?}"
        );
    }
    assert!(
        h.client
            .list_sessions(h.project)
            .await
            .unwrap()
            .iter()
            .any(|row| row.session.id == other)
    );

    h.client.interrupt_turn(held).await.unwrap();
    until_idle(&h, h.session).await;
    let rewound = h
        .act(
            None,
            "session.rewind",
            json!({"session": other.0, "checkpoint": 0}),
        )
        .await;
    if let Err(err) = &rewound {
        assert!(
            !matches!(
                err.code,
                SurfaceErrorCode::NeedsApproval | SurfaceErrorCode::NotAllowed
            ),
            "{err:?}"
        );
    }

    let deleted = h
        .act(None, "session.delete", json!({"session": other.0}))
        .await
        .unwrap();
    assert_eq!(
        text(&deleted),
        format!(
            "deleted session #{}, its turns and its browser profile",
            other.0
        )
    );
    assert!(
        !h.client
            .list_sessions(h.project)
            .await
            .unwrap()
            .iter()
            .any(|row| row.session.id == other)
    );
    h.daemon.stop().await.unwrap();
}

#[tokio::test]
async fn engines_and_agent_options_render() {
    let h = harness("sessions-engines").await;
    let (cap, held) = h.agent(h.session, AgentMode::Plan).await;

    let engines = h.read(Some(&cap), "engines", json!({})).await.unwrap();
    let lines: Vec<String> = text(&engines).lines().map(str::to_owned).collect();
    assert!(lines[0].starts_with("engines · rev "), "{lines:?}");
    assert_eq!(lines[1..], ["claude 1 · installed".to_owned()]);
    assert_eq!(engines["data"]["rows"][0]["kind"], json!("claude"));

    let user = h
        .read(None, "engines", json!({"format": "json"}))
        .await
        .unwrap();
    assert_eq!(user["data"], engines["data"]);

    let options = h
        .read(Some(&cap), "engine.options", json!({"agent": "opencode"}))
        .await;
    assert_eq!(code(options), SurfaceErrorCode::Unavailable);
    let bad = h
        .read(Some(&cap), "engine.options", json!({"agent": "Open Code"}))
        .await;
    assert_eq!(code(bad), SurfaceErrorCode::BadInput);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn project_open_needs_the_write_grant() {
    let h = harness("sessions-open").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let root = project_root("sessions-open-new");
    let input = json!({"root": root.to_string_lossy()});

    let agent = h.act(Some(&cap), "project.open", input.clone()).await;
    assert_eq!(code(agent), SurfaceErrorCode::NeedsGrant);
    let before = h.client.list_projects().await.unwrap().len();

    let opened = h.act(None, "project.open", input).await.unwrap();
    let id = opened["data"]["project"].as_i64().unwrap();
    assert!(
        text(&opened).starts_with(&format!("opened project #{id} \"")),
        "{}",
        text(&opened)
    );
    let projects = h.client.list_projects().await.unwrap();
    assert_eq!(projects.len(), before + 1);
    assert!(projects.iter().any(|p| p.id.0 == id));
    h.finish(&[held]).await;
}

#[tokio::test]
async fn session_errors_teach() {
    let h = harness("sessions-errors").await;
    let other = second_session(&h).await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let planner = second_session(&h).await;
    let (plan_cap, plan_held) = h.agent(planner, AgentMode::Plan).await;
    let busy = h
        .client
        .start_turn(turn(other, AgentMode::Build, "hold the other one"))
        .await
        .unwrap();
    let idle = second_session(&h).await;

    let mut texts = vec![
        teach(
            h.act(
                Some(&cap),
                "session.send",
                json!({"session": h.session.0, "text": "hi"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.send",
                json!({"session": 99, "text": "hi"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.send",
                json!({"session": other.0, "text": "hi"}),
            )
            .await,
        ),
        teach(
            h.act(
                Some(&plan_cap),
                "session.send",
                json!({"session": idle.0, "text": "hi"}),
            )
            .await,
        ),
        teach(
            h.act(Some(&cap), "session.interrupt", json!({"session": idle.0}))
                .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.interrupt",
                json!({"session": h.session.0}),
            )
            .await,
        ),
        teach(
            h.act(Some(&cap), "session.delete", json!({"session": idle.0}))
                .await,
        ),
        teach(
            h.act(
                Some(&cap),
                "session.rewind",
                json!({"session": idle.0, "checkpoint": 2}),
            )
            .await,
        ),
        teach(
            h.act(Some(&cap), "session.update", json!({"title": "   "}))
                .await,
        ),
        teach(
            h.read(
                Some(&cap),
                "session.transcript",
                json!({"session": idle.0, "full_turn": 9}),
            )
            .await,
        ),
        teach(
            h.read(None, "session.transcript", json!({"turns": 2}))
                .await,
        ),
        teach(
            h.act(Some(&cap), "project.open", json!({"root": "site"}))
                .await,
        ),
        teach(
            h.read(Some(&cap), "engine.options", json!({"agent": "opencode"}))
                .await,
        ),
    ];
    texts.push(teach(
        h.act(Some(&cap), "session.send", json!({"session": idle.0}))
            .await,
    ));
    insta::assert_snapshot!(texts.join("\n---\n"));
    h.finish(&[held, plan_held, busy]).await;
}
