#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use common::harness::{Harness, code, harness, project_root};
use forge_core::ProjectId;
use forge_core::agent::AgentMode;
use forge_core::ipc_settings::{
    SettingSet, SettingsCall, SettingsError, SettingsLayer, SettingsReply,
};
use forge_core::surface::SurfaceErrorCode;
use serde_json::{Value, json};

fn text(value: &Value) -> String {
    value["text"].as_str().unwrap().to_owned()
}

async fn rows(h: &Harness, project: ProjectId) -> Value {
    let read = h
        .read(None, "settings", json!({"project": project.0}))
        .await
        .unwrap();
    read["data"].clone()
}

async fn row(h: &Harness, project: ProjectId, key: &str) -> Value {
    rows(h, project).await["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"] == key)
        .cloned()
        .unwrap()
}

async fn person_sets(h: &Harness, project: ProjectId, input: Value) {
    let mut input = input;
    input["project"] = json!(project.0);
    h.act(None, "settings.set", input).await.unwrap();
}

async fn other_project(h: &Harness, name: &str) -> ProjectId {
    h.client
        .open_project(project_root(name))
        .await
        .unwrap()
        .0
        .id
}

#[tokio::test]
async fn settings_set_refuses_a_security_key_for_agents() {
    let h = harness("settings-security").await;
    let other = other_project(&h, "settings-security-other").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    for input in [
        json!({"key": "workspace.grant", "text": "write"}),
        json!({"key": "workspace.grant", "text": "read", "project": h.project.0}),
        json!({"key": "workspace.grant", "clear": true}),
        json!({"key": "workspace.grant", "text": "write", "layer": "app"}),
    ] {
        let err = h
            .act(Some(&cap), "settings.set", input.clone())
            .await
            .expect_err("security key");
        assert_eq!(err.code, SurfaceErrorCode::NotAllowed, "{input}");
        assert_eq!(
            err.message, "workspace.grant is a security setting; only people can change it",
            "{input}"
        );
        assert_eq!(
            err.next.as_deref(),
            Some("ask the user (Settings arrive in M8)")
        );
    }
    for key in [
        "Workspace.Grant",
        "workspace.grant ",
        "workspace_grant",
        "WORKSPACE.GRANT",
        "workspace.grant\u{200b}",
    ] {
        let refused = h
            .act(
                Some(&cap),
                "settings.set",
                json!({"key": key, "text": "write"}),
            )
            .await;
        assert_eq!(code(refused), SurfaceErrorCode::BadInput, "{key:?}");
    }
    let elsewhere = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "workspace.grant", "text": "write", "project": other.0}),
        )
        .await;
    assert_eq!(code(elsewhere), SurfaceErrorCode::NeedsGrant);

    for project in [h.project, other] {
        let grant = row(&h, project, "workspace.grant").await;
        assert_eq!(grant["value"], "none");
        assert_eq!(grant["source"], "default");
    }
    let still_out = h
        .read(Some(&cap), "settings", json!({"project": other.0}))
        .await;
    assert_eq!(code(still_out), SurfaceErrorCode::NeedsGrant);
    h.finish(&[held]).await;
}

#[tokio::test]
async fn people_can_set_security_keys() {
    let h = harness("settings-people").await;
    let done = h
        .act(
            None,
            "settings.set",
            json!({"key": "workspace.grant", "text": "read", "project": h.project.0}),
        )
        .await
        .unwrap();
    assert!(
        text(&done).starts_with("workspace.grant = \"read\" (rev "),
        "{}",
        text(&done)
    );
    let grant = row(&h, h.project, "workspace.grant").await;
    assert_eq!(grant["value"], "read");
    assert_eq!(grant["source"], "project");

    let typed = h
        .client
        .settings(SettingsCall::Set(SettingSet {
            project: h.project,
            layer: SettingsLayer::Project,
            key: "workspace.grant".into(),
            value: Some(json!("write")),
            rev: None,
        }))
        .await
        .unwrap();
    assert!(matches!(typed, SettingsReply::Set { .. }), "{typed:?}");
    assert_eq!(
        row(&h, h.project, "workspace.grant").await["value"],
        "write"
    );

    let app = h
        .client
        .settings(SettingsCall::Set(SettingSet {
            project: h.project,
            layer: SettingsLayer::App,
            key: "workspace.grant".into(),
            value: Some(json!("write")),
            rev: None,
        }))
        .await
        .unwrap();
    assert_eq!(
        app,
        SettingsReply::Refused(SettingsError::LayerNotAllowed {
            key: "workspace.grant".into()
        })
    );
    h.finish(&[]).await;
}

#[tokio::test]
async fn agent_cannot_write_the_app_layer() {
    let h = harness("settings-app-layer").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let err = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "session.compact_at", "number": 50, "layer": "app"}),
        )
        .await
        .expect_err("app layer");
    assert_eq!(err.code, SurfaceErrorCode::NotAllowed);
    assert!(err.message.contains("app layer is people-only"), "{err:?}");
    let at = row(&h, h.project, "session.compact_at").await;
    assert_eq!(at["value"], 70);
    assert_eq!(at["source"], "default");

    let own = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "session.compact_at", "number": 50}),
        )
        .await
        .unwrap();
    assert!(
        text(&own).starts_with(&format!(
            "session.compact_at = 50 in project {} (rev ",
            h.project.0
        )),
        "{}",
        text(&own)
    );
    h.finish(&[held]).await;
}

#[tokio::test]
async fn project_value_overrides_app_which_overrides_default() {
    let h = harness("settings-layers").await;
    let other = other_project(&h, "settings-layers-other").await;
    person_sets(
        &h,
        h.project,
        json!({"key": "session.compact_at", "number": 60, "layer": "app"}),
    )
    .await;
    person_sets(
        &h,
        h.project,
        json!({"key": "session.compact_at", "number": 85}),
    )
    .await;

    let at = row(&h, h.project, "session.compact_at").await;
    assert_eq!(
        (at["value"].clone(), at["source"].clone()),
        (json!(85), json!("project"))
    );
    let at = row(&h, other, "session.compact_at").await;
    assert_eq!(
        (at["value"].clone(), at["source"].clone()),
        (json!(60), json!("app"))
    );

    person_sets(
        &h,
        h.project,
        json!({"key": "session.compact_at", "clear": true}),
    )
    .await;
    let at = row(&h, h.project, "session.compact_at").await;
    assert_eq!(
        (at["value"].clone(), at["source"].clone()),
        (json!(60), json!("app"))
    );

    person_sets(
        &h,
        h.project,
        json!({"key": "session.compact_at", "clear": true, "layer": "app"}),
    )
    .await;
    let at = row(&h, h.project, "session.compact_at").await;
    assert_eq!(
        (at["value"].clone(), at["source"].clone()),
        (json!(70), json!("default"))
    );

    let read = h
        .read(None, "settings", json!({"project": h.project.0}))
        .await
        .unwrap();
    let lines: Vec<String> = text(&read).lines().skip(1).map(str::to_owned).collect();
    insta::assert_snapshot!(lines.join("\n"));
    h.finish(&[]).await;
}

#[tokio::test]
async fn set_answers_with_an_undo_call() {
    let h = harness("settings-undo").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let first = h
        .client
        .act(
            Some(cap.clone()),
            "settings.set",
            json!({"key": "dev.command", "text": "cargo run -p forge-app"}),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first.undo.as_deref(),
        Some(r#"forge_do("settings.set", {"key": "dev.command", "clear": true})"#)
    );
    let second = h
        .client
        .act(
            Some(cap.clone()),
            "settings.set",
            json!({"key": "dev.command", "text": "npm run dev"}),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        second.undo.as_deref(),
        Some(
            r#"forge_do("settings.set", {"key": "dev.command", "text": "cargo run -p forge-app"})"#
        )
    );
    h.act(
        Some(&cap),
        "settings.set",
        json!({"key": "dev.command", "text": "cargo run -p forge-app"}),
    )
    .await
    .unwrap();
    let dev = row(&h, h.project, "dev.command").await;
    assert_eq!(dev["value"], "cargo run -p forge-app");
    h.act(
        Some(&cap),
        "settings.set",
        json!({"key": "dev.command", "clear": true}),
    )
    .await
    .unwrap();
    let dev = row(&h, h.project, "dev.command").await;
    assert_eq!(dev["value"], Value::Null);
    assert_eq!(dev["source"], "default");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn set_with_an_old_rev_is_stale() {
    let h = harness("settings-stale").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let seen = h.read(Some(&cap), "settings", json!({})).await.unwrap();
    let seen_rev = seen["data"]["rev"].as_u64().unwrap();

    person_sets(
        &h,
        h.project,
        json!({"key": "dev.command", "text": "npm run dev"}),
    )
    .await;
    let err = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "dev.command", "text": "make dev", "rev": seen_rev}),
        )
        .await
        .expect_err("stale");
    assert_eq!(err.code, SurfaceErrorCode::Stale);
    assert_eq!(err.next.as_deref(), Some(r#"forge_read("settings")"#));
    assert_eq!(
        row(&h, h.project, "dev.command").await["value"],
        "npm run dev"
    );

    let fresh = h.read(Some(&cap), "settings", json!({})).await.unwrap();
    let fresh_rev = fresh["data"]["rev"].as_u64().unwrap();
    assert!(fresh_rev > seen_rev);
    h.act(
        Some(&cap),
        "settings.set",
        json!({"key": "dev.command", "text": "make dev", "rev": fresh_rev}),
    )
    .await
    .unwrap();
    let untouched = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "session.compact_at", "number": 80, "rev": seen_rev}),
        )
        .await;
    assert!(untouched.is_ok(), "{untouched:?}");
    assert_eq!(row(&h, h.project, "dev.command").await["value"], "make dev");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn set_after_a_clear_with_an_old_rev_is_stale() {
    let h = harness("settings-stale-clear").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    person_sets(
        &h,
        h.project,
        json!({"key": "dev.command", "text": "npm run dev"}),
    )
    .await;
    let seen = h.read(Some(&cap), "settings", json!({})).await.unwrap();
    let seen_rev = seen["data"]["rev"].as_u64().unwrap();

    person_sets(&h, h.project, json!({"key": "dev.command", "clear": true})).await;
    let err = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "dev.command", "text": "make dev", "rev": seen_rev}),
        )
        .await
        .expect_err("stale after clear");
    assert_eq!(err.code, SurfaceErrorCode::Stale);
    assert_eq!(
        row(&h, h.project, "dev.command").await["value"],
        Value::Null
    );

    let fresh = h.read(Some(&cap), "settings", json!({})).await.unwrap();
    let fresh_rev = fresh["data"]["rev"].as_u64().unwrap();
    h.act(
        Some(&cap),
        "settings.set",
        json!({"key": "dev.command", "text": "make dev", "rev": fresh_rev}),
    )
    .await
    .unwrap();
    assert_eq!(row(&h, h.project, "dev.command").await["value"], "make dev");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn wrong_kind_teaches_the_expected_kind() {
    let h = harness("settings-kind").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;
    let mut texts = Vec::new();
    for input in [
        json!({"key": "session.compact_at", "text": "80"}),
        json!({"key": "session.compact_at", "number": 200}),
        json!({"key": "pair.default", "text": "opus-gpt"}),
        json!({"key": "dev.command", "text": "line one\nline two"}),
        json!({"key": "verify.commands", "list": vec!["cargo test"; 11]}),
        json!({"key": "dev.command", "text": "a", "number": 1}),
    ] {
        let err = h
            .act(Some(&cap), "settings.set", input.clone())
            .await
            .expect_err("wrong kind");
        assert_eq!(err.code, SurfaceErrorCode::BadInput, "{input}");
        texts.push(err.to_text());
    }
    insta::assert_snapshot!(texts.join("\n---\n"));
    let at = row(&h, h.project, "session.compact_at").await;
    assert_eq!(at["source"], "default");
    h.finish(&[held]).await;
}

#[tokio::test]
async fn read_grant_lets_an_agent_read_another_project_but_not_write() {
    let h = harness("settings-grant").await;
    let other = other_project(&h, "settings-grant-other").await;
    let (cap, held) = h.agent(h.session, AgentMode::Build).await;

    let before = h
        .read(Some(&cap), "settings", json!({"project": other.0}))
        .await;
    assert_eq!(code(before), SurfaceErrorCode::NeedsGrant);

    person_sets(
        &h,
        h.project,
        json!({"key": "workspace.grant", "text": "read"}),
    )
    .await;
    let read = h
        .read(Some(&cap), "settings", json!({"project": other.0}))
        .await
        .unwrap();
    assert!(
        text(&read).starts_with(&format!("settings · project {} · rev ", other.0)),
        "{}",
        text(&read)
    );
    let sessions = h
        .read(Some(&cap), "sessions", json!({"project": other.0}))
        .await;
    assert!(sessions.is_ok(), "{sessions:?}");
    let write = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "dev.command", "text": "npm run dev", "project": other.0}),
        )
        .await;
    assert_eq!(code(write), SurfaceErrorCode::NeedsGrant);

    person_sets(
        &h,
        h.project,
        json!({"key": "workspace.grant", "text": "write"}),
    )
    .await;
    let elsewhere = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "dev.command", "text": "npm run dev", "project": other.0}),
        )
        .await
        .expect_err("own project only");
    assert_eq!(elsewhere.code, SurfaceErrorCode::NotAllowed);
    assert_eq!(
        elsewhere.message,
        "agents change settings only in their own project"
    );
    let grant_there = h
        .act(
            Some(&cap),
            "settings.set",
            json!({"key": "workspace.grant", "text": "write", "project": other.0}),
        )
        .await;
    assert_eq!(code(grant_there), SurfaceErrorCode::NotAllowed);
    assert_eq!(row(&h, other, "dev.command").await["value"], Value::Null);
    assert_eq!(row(&h, other, "workspace.grant").await["value"], "none");

    person_sets(
        &h,
        h.project,
        json!({"key": "workspace.grant", "clear": true}),
    )
    .await;
    let revoked = h
        .read(Some(&cap), "settings", json!({"project": other.0}))
        .await;
    assert_eq!(code(revoked), SurfaceErrorCode::NeedsGrant);
    h.finish(&[held]).await;
}
