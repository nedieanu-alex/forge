#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::harness::{code, harness, project_root, row_ids, turn};
use forge_core::agent::{AgentEvent, AgentMode};
use forge_core::hydra::McpCap;
use forge_core::surface::SurfaceErrorCode;
use forge_core::{SessionId, Topic};
use forge_daemon::client::{self, Client};
use serde_json::json;

#[tokio::test]
async fn read_sessions_lists_the_same_rows_as_list_sessions() {
    let h = harness("read-sessions").await;
    for _ in 0..2 {
        h.client.create_session(h.project).await.unwrap();
    }
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let mut typed: Vec<i64> = h
        .client
        .list_sessions(h.project)
        .await
        .unwrap()
        .iter()
        .map(|row| row.session.id.0)
        .collect();
    typed.sort_unstable_by(|a, b| b.cmp(a));

    let agent = h.read(Some(&cap), "sessions", json!({})).await.unwrap();
    assert_eq!(row_ids(&agent), typed);
    let first = agent["text"]
        .as_str()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    assert!(
        first.starts_with(&format!(
            "sessions · project {} · 3 total · rev ",
            h.project.0
        )),
        "{first}"
    );
    let user = h
        .read(
            None,
            "sessions",
            json!({"project": h.project.0, "format": "json"}),
        )
        .await
        .unwrap();
    assert_eq!(row_ids(&user), typed);
    let page = h
        .read(
            Some(&cap),
            "sessions",
            json!({"limit": 1, "after": typed[0]}),
        )
        .await
        .unwrap();
    assert_eq!(row_ids(&page), [typed[1]]);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn act_session_create_reaches_the_typed_handler() {
    let h = harness("act-create").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let mut listener = Client::connect(&h.daemon.data, "surface-listener")
        .await
        .unwrap();
    let after = h.client.status().await.unwrap().last_seq;
    listener.subscribe(after, None).await.unwrap();

    let typed = h.client.create_session(h.project).await.unwrap().session.id;
    let acted = h
        .act(Some(&cap), "session.create", json!({}))
        .await
        .unwrap();
    let created = SessionId(acted["data"]["session"].as_i64().unwrap());
    assert_eq!(
        acted["text"].as_str().unwrap(),
        format!(
            "created session #{} in project {} (idle, claude default)",
            created.0, h.project.0
        )
    );
    assert_eq!(acted["data"]["project"], json!(h.project.0));

    let rows = h.client.list_sessions(h.project).await.unwrap();
    assert!(rows.iter().any(|row| row.session.id == created));

    let mut typed_kinds = Vec::new();
    let mut acted_kinds = Vec::new();
    while acted_kinds.is_empty() {
        let (_, event) = tokio::time::timeout(Duration::from_secs(5), listener.next_event())
            .await
            .expect("event timed out")
            .unwrap();
        if event.topic != Topic::project(h.project) {
            continue;
        }
        let Ok(AgentEvent::SessionUpdated(row)) = serde_json::from_value(event.payload) else {
            continue;
        };
        if row.session.id == typed {
            typed_kinds.push(event.kind);
        } else if row.session.id == created {
            acted_kinds.push(event.kind);
        }
    }
    assert_eq!(typed_kinds, ["session.updated"]);
    assert_eq!(acted_kinds, typed_kinds);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn agent_cannot_touch_another_project_without_grant() {
    let h = harness("grant").await;
    let (other, _) = h
        .client
        .open_project(project_root("grant-other"))
        .await
        .unwrap();
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let create = h
        .act(Some(&cap), "session.create", json!({"project": other.id.0}))
        .await;
    assert_eq!(code(create), SurfaceErrorCode::NeedsGrant);
    let read = h
        .read(Some(&cap), "sessions", json!({"project": other.id.0}))
        .await;
    assert_eq!(code(read), SurfaceErrorCode::NeedsGrant);
    assert!(h.client.list_sessions(other.id).await.unwrap().is_empty());
    let wait = h
        .client
        .wait(Some(cap.clone()), Vec::new(), Some(SessionId(i64::MAX)), 1)
        .await
        .unwrap();
    assert_eq!(code(wait), SurfaceErrorCode::NotFound);

    let projects = h.read(Some(&cap), "projects", json!({})).await.unwrap();
    assert_eq!(row_ids(&projects), [h.project.0]);
    assert_eq!(projects["data"]["total"], json!(2));
    assert_eq!(projects["data"]["hidden"], json!(1));
    let everyone = h.read(None, "projects", json!({})).await.unwrap();
    assert_eq!(everyone["data"]["hidden"], json!(0));

    let own = h
        .act(
            Some(&cap),
            "session.create",
            json!({"project": h.project.0}),
        )
        .await;
    assert!(own.is_ok(), "{own:?}");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn plan_turn_cap_cannot_write() {
    let h = harness("plan-cap").await;
    let (cap, held) = h.agent(h.session, AgentMode::Plan).await;

    let refused = h.act(Some(&cap), "session.create", json!({})).await;
    let err = refused.expect_err("plan turns only read");
    assert_eq!(err.code, SurfaceErrorCode::NotAllowed);
    assert!(err.message.contains("switch to Build"), "{}", err.message);
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 1);
    assert!(h.read(Some(&cap), "sessions", json!({})).await.is_ok());

    let forged = McpCap::try_from("0".repeat(32)).unwrap();
    let unknown = h.read(Some(&forged), "sessions", json!({})).await;
    assert_eq!(code(unknown), SurfaceErrorCode::NotAllowed);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn unknown_action_and_bad_input_errors() {
    let h = harness("errors").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let cap = Some(&cap);
    let texts = [
        h.act(cap, "sesion.create", json!({})).await,
        h.act(cap, "session.create", json!({"titel": "x"})).await,
        h.act(cap, "session.create", json!({"project": "three"}))
            .await,
        h.read(cap, "sesions", json!({})).await,
        h.read(cap, "sessions", json!({"limit": 500})).await,
    ]
    .into_iter()
    .map(|result| result.expect_err("expected an error").to_text())
    .chain([h
        .client
        .wait(cap.cloned(), vec!["turn.ended".into()], None, 1)
        .await
        .unwrap()
        .expect_err("unknown topic")
        .to_text()])
    .collect::<Vec<_>>();
    suggests(
        &texts[0],
        "unknown_action: no action `sesion.create`",
        "session.create",
    );
    suggests(
        &texts[3],
        "unknown_resource: no resource `sesions`",
        "sessions",
    );
    suggests(
        &texts[5],
        "unknown_topic: no topic `turn.ended`",
        "session.turn.ended",
    );
    let expected = [
        "bad_input: `session.create`: unknown field `titel`\nvalid: project\nexample: forge_do(\"session.create\", {})\nnext: did you mean `project`?",
        "bad_input: `session.create`: field `project` must be an integer\nexample: forge_do(\"session.create\", {})\nnext: input: project?: int",
        "bad_input: `sessions`: field `limit` must be within 1..100\nexample: forge_read(\"sessions\", {})\nnext: input: limit?: 1..100, after?: int, project?: int",
    ];
    assert_eq!([&texts[1], &texts[2], &texts[4]], expected);
    h.finish(&[held]).await;
}

fn suggests(text: &str, head: &str, intended: &str) {
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(lines[0], head, "{text}");
    let valid: Vec<&str> = lines[1]
        .strip_prefix("valid: ")
        .unwrap_or_else(|| panic!("{text}"))
        .split(", ")
        .collect();
    assert!(valid.contains(&intended), "{text}");
    assert!(valid.len() <= 3, "{text}");
    assert_eq!(lines[2], "next: call forge_find to list ids", "{text}");
}

#[tokio::test]
async fn user_actor_act_needs_project() {
    let h = harness("user-project").await;
    let missing = h.act(None, "session.create", json!({})).await;
    let err = missing.expect_err("user must name a project");
    assert_eq!(err.code, SurfaceErrorCode::BadInput);
    assert!(err.to_text().contains("project"), "{}", err.to_text());
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 1);

    let made = h
        .act(None, "session.create", json!({"project": h.project.0}))
        .await
        .unwrap();
    assert_eq!(made["data"]["project"], json!(h.project.0));
    assert_eq!(h.client.list_sessions(h.project).await.unwrap().len(), 2);
    h.finish(&[]).await;
}

#[tokio::test]
async fn wait_returns_own_project_turn_end_and_times_out() {
    let h = harness("wait").await;
    let (other, _) = h
        .client
        .open_project(project_root("wait-other"))
        .await
        .unwrap();
    let foreign = h.client.create_session(other.id).await.unwrap().session.id;
    let sibling = h.client.create_session(h.project).await.unwrap().session.id;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let idle = h
        .client
        .wait(Some(cap.clone()), Vec::new(), None, 1)
        .await
        .unwrap()
        .unwrap();
    assert!(idle.timed_out && idle.lines.is_empty(), "{idle:?}");

    let refused = h
        .client
        .wait(Some(cap.clone()), Vec::new(), Some(foreign), 1)
        .await
        .unwrap();
    assert_eq!(code(refused), SurfaceErrorCode::NeedsGrant);

    let waiter = Client::connect(&h.daemon.data, "surface-waiter")
        .await
        .unwrap();
    let topics = vec!["session.turn.ended".to_owned()];
    let pending = tokio::spawn({
        let cap = cap.clone();
        async move { waiter.wait(Some(cap), topics, None, 20).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let foreign_turn = h
        .client
        .start_turn(turn(foreign, AgentMode::Build, "finish"))
        .await
        .unwrap();
    let own_turn = h
        .client
        .start_turn(turn(sibling, AgentMode::Build, "finish"))
        .await
        .unwrap();
    let got = pending.await.unwrap().unwrap().unwrap();
    assert!(!got.timed_out);
    assert_eq!(
        got.lines,
        [format!(
            "session #{} turn #{} ended · completed · 12.3k in / 1.1k out",
            sibling.0, own_turn.0
        )],
        "foreign turn #{} must not show",
        foreign_turn.0
    );
    assert!(got.rev > idle.rev);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn wait_budget_is_capped_at_55() {
    assert_eq!(client::wait_timeout(600), Duration::from_secs(65));
    assert_eq!(client::wait_timeout(55), Duration::from_secs(65));
    assert_eq!(client::wait_timeout(5), Duration::from_secs(30));
}
