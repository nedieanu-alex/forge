//! Hydra domain and wire-shape tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;

use forge_core::agent::{AgentMode, EffortLevel, ModelId, TurnId, TurnRow};
use forge_core::engine::{EngineErrorKind, EngineKind, TimeoutKind, TurnEnd};
use forge_core::hydra::{
    Actor, CreateHead, HeadCall, HeadEvent, HeadId, HeadPhase, HeadRecord, HeadRow, HeadSlug,
    HeadSummary, HeadsConfig, HydraPair, MergeOutcome, Notice, NoticeId, NoticeKind, PairError,
    ROLES, RecipeId, RoleId, WaitHeads, WaitMode, WaitResult, authorize, builtin_recipe,
    builtin_recipes, derive_phase,
};
use forge_core::{SessionId, UnixMs};

fn create() -> CreateHead {
    CreateHead {
        role: RoleId::try_from("worker").unwrap(),
        brief: "implement pagination".to_owned(),
        name: Some("pagination".to_owned()),
    }
}

fn rec() -> HeadRecord {
    HeadRecord {
        id: HeadId(2),
        lead: SessionId(1),
        session: SessionId(3),
        slug: HeadSlug::try_from("h1-pagination").unwrap(),
        role: RoleId::try_from("worker").unwrap(),
        spec: builtin_recipes()[0]
            .engine_for(&RoleId::try_from("worker").unwrap())
            .unwrap(),
        branch: Some("forge/head/h1-pagination".to_owned()),
        base_oid: Some("abc123".to_owned()),
        merged_tip: None,
        pending_message: None,
        created_ms: 100,
        closed_ms: None,
    }
}

fn row() -> HeadRow {
    HeadRow {
        id: HeadId(2),
        lead: SessionId(1),
        session: SessionId(3),
        slug: HeadSlug::try_from("h1-pagination").unwrap(),
        role: RoleId::try_from("worker").unwrap(),
        spec: rec().spec,
        branch: Some("forge/head/h1-pagination".to_owned()),
        phase: HeadPhase::Done,
        now: Some("thinking".to_owned()),
        added: 10,
        removed: 2,
        commits: 1,
        merged: false,
    }
}

fn turn(outcome: Option<TurnEnd>, ended_ms: Option<UnixMs>) -> TurnRow {
    TurnRow {
        id: TurnId(9),
        session: SessionId(3),
        n: 1,
        mode: AgentMode::Build,
        engine: EngineKind::Codex,
        model: None,
        effort: None,
        started_ms: 100,
        ended_ms,
        outcome,
        resume_token: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd_micros: None,
        checkpoint_ref: None,
    }
}

#[test]
fn create_head_has_no_engine_or_model_field() {
    let value = serde_json::to_value(create()).unwrap();
    let object = value.as_object().unwrap();
    for forbidden in ["engine", "model", "effort"] {
        assert!(!object.contains_key(forbidden), "{object:?}");
    }
    assert_eq!(object.keys().len(), 3);
}

#[test]
fn unknown_field_in_create_is_rejected() {
    let err = serde_json::from_str::<CreateHead>(
        r#"{"role":"worker","brief":"x","name":null,"engine":"codex"}"#,
    )
    .expect_err("unknown engine field must be rejected");
    assert!(err.to_string().contains("unknown field"));
}

#[test]
fn pair_binding_resolves_engine_from_role() {
    let recipes = builtin_recipes();
    assert_eq!(recipes[0].id.as_str(), "opus-codex");
    let worker = RoleId::try_from("worker").unwrap();
    let spec = recipes[0].engine_for(&worker).unwrap();
    assert_eq!(spec.engine, EngineKind::Codex);
    assert_eq!(spec.model.as_ref().map(ModelId::as_str), Some("gpt-5.5"));
    assert_eq!(
        spec.effort.as_ref().map(EffortLevel::as_str),
        Some("medium")
    );

    let sonnet = builtin_recipe(&RecipeId::try_from("opus-sonnet").unwrap()).unwrap();
    let scout = sonnet
        .engine_for(&RoleId::try_from("scout").unwrap())
        .unwrap();
    assert_eq!(scout.model.as_ref().map(ModelId::as_str), Some("haiku"));
}

#[test]
fn lead_cannot_use_a_role_the_pair_lacks() {
    let worker = RoleId::try_from("worker").unwrap();
    let pair = HydraPair {
        id: RecipeId::try_from("opus-codex").unwrap(),
        label: "test".to_owned(),
        lead: builtin_recipes()[0].lead.clone(),
        heads: HeadsConfig::PerRole(BTreeMap::from([(
            worker.clone(),
            builtin_recipes()[0].engine_for(&worker).unwrap(),
        )])),
        max_heads: 1,
    };
    let err = pair
        .engine_for(&RoleId::try_from("architect").unwrap())
        .expect_err("unbound role");
    assert!(matches!(err, PairError::NoSuchRole { .. }));
    assert!(err.to_string().contains("worker"));
}

#[test]
fn authorize_matrix() {
    let lead = Actor::Lead(SessionId(1));
    let create = HeadCall::Create(create());
    let wait = HeadCall::Wait(WaitHeads {
        ids: None,
        mode: WaitMode::Any,
        budget_s: Some(1),
    });
    let merge = HeadCall::Merge { head: HeadId(2) };
    let send = HeadCall::Send {
        head: HeadId(2),
        message: "continue".to_owned(),
    };
    let interrupt = HeadCall::Interrupt { head: HeadId(2) };
    let close = HeadCall::Close {
        head: HeadId(2),
        discard: false,
    };
    let diff = HeadCall::Diff { head: HeadId(2) };
    let open = HeadCall::Open { head: HeadId(2) };

    for call in [
        &create,
        &wait,
        &merge,
        &send,
        &interrupt,
        &close,
        &HeadCall::List,
    ] {
        authorize(lead, call).unwrap();
    }
    for call in [&send, &interrupt, &close, &HeadCall::List, &diff, &open] {
        authorize(Actor::User, call).unwrap();
    }
    for call in [&create, &wait, &merge] {
        assert!(authorize(Actor::User, call).is_err(), "{call:?}");
    }
    for call in [&diff, &open] {
        assert!(authorize(lead, call).is_err(), "{call:?}");
    }
}

#[test]
fn derive_phase_table() {
    let mut record = rec();
    let completed = turn(Some(TurnEnd::Completed { exit_code: Some(0) }), Some(200));
    let interrupted = turn(Some(TurnEnd::Interrupted), Some(200));
    let timed_out = turn(
        Some(TurnEnd::TimedOut {
            kind: TimeoutKind::Idle,
        }),
        Some(200),
    );
    let failed = turn(
        Some(TurnEnd::Failed {
            kind: EngineErrorKind::Process,
        }),
        Some(200),
    );
    let open = turn(None, None);

    assert_eq!(derive_phase(&record, None, true, true), HeadPhase::Escaped);
    assert_eq!(
        derive_phase(&record, Some(&completed), true, false),
        HeadPhase::Running
    );
    assert_eq!(
        derive_phase(&record, Some(&completed), false, false),
        HeadPhase::Done
    );
    assert_eq!(
        derive_phase(&record, Some(&interrupted), false, false),
        HeadPhase::Paused
    );
    assert_eq!(
        derive_phase(&record, Some(&timed_out), false, false),
        HeadPhase::Failed
    );
    assert_eq!(
        derive_phase(&record, Some(&failed), false, false),
        HeadPhase::Failed
    );
    assert_eq!(
        derive_phase(&record, Some(&open), false, false),
        HeadPhase::Paused
    );
    assert_eq!(derive_phase(&record, None, false, false), HeadPhase::Paused);
    record.closed_ms = Some(300);
    assert_eq!(
        derive_phase(&record, Some(&completed), true, true),
        HeadPhase::Closed
    );
}

#[test]
fn hydra_wire_json_snapshot() {
    let create_call = HeadCall::Create(create());
    let wait_call = HeadCall::Wait(WaitHeads {
        ids: Some(vec![HeadId(2)]),
        mode: WaitMode::All,
        budget_s: Some(45),
    });
    let notice = Notice {
        id: NoticeId(4),
        lead: SessionId(1),
        head: HeadId(2),
        kind: NoticeKind::Done,
        text: "Head 2 finished".to_owned(),
        created_ms: 150,
        delivered_ms: None,
    };
    let wait = WaitResult {
        settled: vec![HeadSummary {
            row: row(),
            last_message: "done".to_owned(),
            files: vec!["src/lib.rs".to_owned()],
        }],
        pending: vec![HeadId(5)],
        timed_out: false,
        notices: vec![notice.clone()],
    };
    let values = serde_json::json!({
        "create": create(),
        "create_call": create_call,
        "wait_call": wait_call,
        "row": row(),
        "wait_result": wait,
        "merge_outcome": MergeOutcome::Merged { files: 1, added: 10, removed: 2 },
        "notice_event": HeadEvent::Notice { notice },
    });
    insta::assert_json_snapshot!(values);
}

#[test]
fn role_instructions_are_static_and_bounded() {
    assert_eq!(ROLES.len(), 5);
    for role in ROLES {
        assert!(
            role.instructions.len() <= 600,
            "{} too long",
            role.id.as_str()
        );
        assert!(role.instructions.contains("never push"));
        assert!(role.instructions.contains("never touch `.git`"));
    }
}
