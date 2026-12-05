use serde_json::{Value, json};

use super::catalogue::{ReadFormat, cut, input_project, snake, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::sessions::PROJECT;
use super::spec::{
    ActOutcome, ActionSpec, BindCtx, Class, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope,
    Undo,
};
use crate::ipc::{Reply, Request};
use crate::ipc_settings::{SettingSet, SettingsCall, SettingsError, SettingsLayer, SettingsReply};
use crate::settings::{
    COMPACT_AT, DEV_COMMAND, PAIR_DEFAULT, SettingKind, VERIFY_COMMANDS, WORKSPACE_GRANT, setting,
};
use crate::{Event, ProjectId};

pub const FEATURE: &str = "settings";
pub const SETTINGS: &str = "settings";
pub const SETTINGS_SET: &str = "settings.set";
pub const SETTINGS_CHANGED: &str = "settings.changed";
pub const HUB_CHANGED: &str = "settings.changed";

pub const EXPOSE_READ: Exposure = Exposure::Resource(SETTINGS);
pub const EXPOSE_SET: Exposure = Exposure::Action(SETTINGS_SET);

pub const LATER: &[&str] = &[];

pub const KEYS: &[&str] = &[
    DEV_COMMAND,
    VERIFY_COMMANDS,
    PAIR_DEFAULT,
    COMPACT_AT,
    WORKSPACE_GRANT,
];

const CAP: usize = super::sessions::TEXT_CAP_BYTES;
const VALUE_CHARS: usize = 300;
const PEOPLE_NEXT: &str = "ask the user (Settings arrive in M8)";

const KEY: Prop = Prop {
    name: "key",
    ty: Ty::Enum(KEYS),
    required: true,
    help: "the setting; forge_read(\"settings\") lists them",
};

const TEXT: Prop = Prop {
    name: "text",
    ty: Ty::Str { max_len: 2000 },
    required: false,
    help: "value of a text or choice setting",
};

const NUMBER: Prop = Prop {
    name: "number",
    ty: Ty::Int {
        min: i64::MIN,
        max: i64::MAX,
    },
    required: false,
    help: "value of a number setting",
};

const FLAG: Prop = Prop {
    name: "flag",
    ty: Ty::Bool,
    required: false,
    help: "value of an on/off setting",
};

const LIST: Prop = Prop {
    name: "list",
    ty: Ty::StrList {
        max_items: 20,
        max_len: 512,
    },
    required: false,
    help: "value of a list setting",
};

const CLEAR: Prop = Prop {
    name: "clear",
    ty: Ty::Bool,
    required: false,
    help: "remove the value so the app value or the default applies",
};

const LAYER: Prop = Prop {
    name: "layer",
    ty: Ty::Enum(&["project", "app"]),
    required: false,
    help: "project (default) or app; the app layer is people-only",
};

const REV: Prop = Prop {
    name: "rev",
    ty: Ty::Int {
        min: 0,
        max: i64::MAX,
    },
    required: false,
    help: "the settings rev you read; refused as stale if the setting changed since",
};

pub static RESOURCES: [ResourceSpec; 1] = [ResourceSpec {
    id: SETTINGS,
    feature: FEATURE,
    help: "this project's settings with where each value comes from",
    scope: Scope::Project,
    params: Schema { props: &[PROJECT] },
    fields: &["key", "value", "source", "security", "live", "rev"],
    bind: bind_read,
    render: render_read,
}];

pub static ACTIONS: [ActionSpec; 1] = [ActionSpec {
    id: SETTINGS_SET,
    feature: FEATURE,
    help: "set or clear one setting; security settings are people-only",
    class: Class::Write,
    scope: Scope::Project,
    input: Schema {
        props: &[KEY, TEXT, NUMBER, FLAG, LIST, CLEAR, LAYER, REV, PROJECT],
    },
    output: "rev",
    example: r#"{"key": "dev.command", "text": "npm run dev"}"#,
    errors: &[
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NeedsGrant,
        SurfaceErrorCode::Stale,
    ],
    undo: Undo::Token,
    bind: bind_set,
    render: render_set,
    self_service: false,
    person: None,
}];

pub static EVENTS: [EventSpec; 1] = [EventSpec {
    topic: SETTINGS_CHANGED,
    feature: FEATURE,
    help: "a setting of this project changed",
    hub_kind: HUB_CHANGED,
    render: render_changed_event,
}];

fn bad(message: impl Into<String>, example: &str) -> SurfaceError {
    SurfaceError {
        code: SurfaceErrorCode::BadInput,
        message: message.into(),
        valid: Vec::new(),
        example: Some(format!("forge_do(\"{SETTINGS_SET}\", {example})")),
        next: None,
    }
}

fn project_of(input: &Value, ctx: &BindCtx) -> ProjectId {
    input_project(input).unwrap_or(ctx.project)
}

fn bind_read(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Settings {
        call: SettingsCall::Read {
            project: project_of(params, ctx),
        },
    })
}

fn bind_set(input: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let key = input
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let clear = input.get("clear").and_then(Value::as_bool) == Some(true);
    let given: Vec<Value> = ["text", "number", "flag", "list"]
        .iter()
        .filter_map(|name| input.get(*name).filter(|v| !v.is_null()).cloned())
        .collect();
    let value = match (given.as_slice(), clear) {
        ([value], false) => Some(value.clone()),
        ([], true) => None,
        _ => {
            return Err(bad(
                "give exactly one of text, number, flag, list, or clear: true",
                r#"{"key": "session.compact_at", "number": 80}"#,
            ));
        }
    };
    let layer = match input.get("layer").and_then(Value::as_str) {
        Some("app") => SettingsLayer::App,
        Some(_) | None => SettingsLayer::Project,
    };
    let rev = input
        .get("rev")
        .and_then(Value::as_i64)
        .and_then(|rev| u64::try_from(rev).ok());
    Ok(Request::Settings {
        call: SettingsCall::Set(SettingSet {
            project: project_of(input, ctx),
            layer,
            key,
            value,
            rev,
        }),
    })
}

fn field_of(value: &Value) -> &'static str {
    match value {
        Value::Bool(_) => "flag",
        Value::Number(_) => "number",
        Value::Array(_) => "list",
        Value::Null | Value::String(_) | Value::Object(_) => "text",
    }
}

fn example_for(key: &str) -> String {
    let value = match setting(key).map(|spec| spec.kind) {
        Some(SettingKind::Text { .. }) | None => r#""text": "npm run dev""#.to_owned(),
        Some(SettingKind::Number { max, .. }) => format!(r#""number": {max}"#),
        Some(SettingKind::Flag) => r#""flag": true"#.to_owned(),
        Some(SettingKind::List { .. }) => r#""list": ["cargo test"]"#.to_owned(),
        Some(SettingKind::Choice(choices)) => {
            format!(r#""text": "{}""#, choices.last().copied().unwrap_or("none"))
        }
    };
    format!(
        "forge_do(\"{SETTINGS_SET}\", {{\"key\": {}, {value}}})",
        json!(key)
    )
}

fn teach(err: SettingsError) -> SurfaceError {
    let (code, message, valid, example, next) = match err {
        SettingsError::UnknownKey { key, known } => (
            SurfaceErrorCode::BadInput,
            format!("no setting `{}`", cut(&key, 80)),
            known,
            None,
            Some(format!("forge_read(\"{SETTINGS}\")")),
        ),
        SettingsError::WrongKind { key, expected } => (
            SurfaceErrorCode::BadInput,
            format!("`{key}` takes {expected}"),
            Vec::new(),
            Some(example_for(&key)),
            None,
        ),
        SettingsError::PeopleOnly { why, .. } => (
            SurfaceErrorCode::NotAllowed,
            why,
            Vec::new(),
            None,
            Some(PEOPLE_NEXT.to_owned()),
        ),
        SettingsError::Stale { current } => (
            SurfaceErrorCode::Stale,
            format!("the setting changed since you read it; settings are at rev {current}"),
            Vec::new(),
            None,
            Some(format!("forge_read(\"{SETTINGS}\")")),
        ),
        SettingsError::LayerNotAllowed { key } => {
            let only = setting(&key).map_or("", |spec| {
                if spec.project_layer && !spec.app_layer {
                    "; it is set per project"
                } else {
                    ""
                }
            });
            (
                SurfaceErrorCode::BadInput,
                format!("`{key}` cannot be set on this layer{only}"),
                Vec::new(),
                None,
                None,
            )
        }
    };
    SurfaceError {
        code,
        message,
        valid,
        example,
        next,
    }
}

fn reply_of(reply: Reply, id: &str) -> Result<SettingsReply, SurfaceError> {
    match reply {
        Reply::Settings {
            reply: SettingsReply::Refused(err),
        } => Err(teach(err)),
        Reply::Settings { reply } => Ok(reply),
        _ => Err(unexpected_reply(id)),
    }
}

fn shown(value: &Value) -> String {
    if value.is_null() {
        "unset".to_owned()
    } else {
        cut(&value.to_string(), VALUE_CHARS)
    }
}

fn render_read(reply: Reply, params: &Value, ctx: &RenderCtx) -> Result<ReadOutcome, SurfaceError> {
    let SettingsReply::View(view) = reply_of(reply, SETTINGS)? else {
        return Err(unexpected_reply(SETTINGS));
    };
    let mut text = format!("{SETTINGS} · project {} · rev {}", view.project.0, view.rev);
    let mut cut_rows = 0;
    for row in &view.rows {
        let mut notes = vec![snake(&row.source)];
        if row.security {
            notes.push("security, people only".to_owned());
        }
        if !row.live {
            notes.push("not used yet (M8)".to_owned());
        }
        let line = format!(
            "{} = {}   {}",
            row.key,
            shown(&row.value),
            notes.join(" · ")
        );
        if text.len() + 1 + line.len() > CAP - 64 {
            cut_rows += 1;
            continue;
        }
        text.push('\n');
        text.push_str(&line);
    }
    if cut_rows > 0 {
        text.push_str(&format!(
            "\n… {cut_rows} more rows: forge_read(\"{SETTINGS}\", {{\"format\": \"json\"}})"
        ));
    }
    let rows: Vec<Value> = view
        .rows
        .iter()
        .map(|row| {
            json!({
                "key": row.key,
                "value": row.value,
                "source": snake(&row.source),
                "security": row.security,
                "live": row.live,
                "rev": row.rev,
            })
        })
        .collect();
    let data = json!({"project": view.project, "rev": view.rev, "rows": rows});
    let text = if ReadFormat::of(params) == ReadFormat::Json {
        data.to_string()
    } else {
        text
    };
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

fn render_set(reply: Reply, input: &Value, ctx: &RenderCtx) -> Result<ActOutcome, SurfaceError> {
    let SettingsReply::Set { key, old, new, rev } = reply_of(reply, SETTINGS_SET)? else {
        return Err(unexpected_reply(SETTINGS_SET));
    };
    let place = ctx
        .only_project
        .map_or_else(String::new, |project| format!(" in project {}", project.0));
    let text = match &new {
        Some(value) => format!("{key} = {}{place} (rev {rev})", shown(value)),
        None => format!("{key} cleared{place} (rev {rev})"),
    };
    let restore = match &old {
        Some(value) => format!("{}: {value}", json!(field_of(value))),
        None => r#""clear": true"#.to_owned(),
    };
    let mut same = String::new();
    if let Some(layer) = input.get("layer").and_then(Value::as_str) {
        same.push_str(&format!(", \"layer\": {}", json!(cut(layer, 16))));
    }
    if let Some(project) = input_project(input) {
        same.push_str(&format!(", \"project\": {}", project.0));
    }
    let undo = format!(
        "forge_do(\"{SETTINGS_SET}\", {{\"key\": {}, {restore}{same}}})",
        json!(key)
    );
    Ok(ActOutcome {
        text,
        data: json!({"key": key, "old": old, "new": new, "rev": rev}),
        undo: Some(undo),
    })
}

fn render_changed_event(event: &Event) -> Option<String> {
    let key = event.payload.get("key")?.as_str()?;
    let rev = event.payload.get("rev")?.as_u64()?;
    let place = match event.payload.get("project").and_then(Value::as_i64) {
        Some(project) => format!("in project {project}"),
        None => "in the app layer".to_owned(),
    };
    Some(format!("settings: {key} changed {place} (rev {rev})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc_settings::{SettingSource, SettingValue, SettingsView};
    use crate::{EventSeq, SessionId, Topic};

    fn ctx() -> BindCtx {
        BindCtx::project(ProjectId(3))
    }

    fn agent_ctx() -> RenderCtx {
        RenderCtx {
            now_ms: 1_800_000_000_000,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: Some(SessionId(42)),
        }
    }

    fn person_ctx() -> RenderCtx {
        RenderCtx {
            only_project: None,
            caller: None,
            ..agent_ctx()
        }
    }

    fn settings(reply: SettingsReply) -> Reply {
        Reply::Settings { reply }
    }

    fn set_of(input: Value) -> Result<SettingSet, SurfaceError> {
        match (ACTIONS[0].bind)(&input, &ctx())? {
            Request::Settings {
                call: SettingsCall::Set(set),
            } => Ok(set),
            other => panic!("bound to {other:?}"),
        }
    }

    fn row(key: &str, value: Value, source: SettingSource) -> SettingValue {
        let spec = setting(key).expect("registered");
        SettingValue {
            key: key.into(),
            value,
            source,
            security: spec.class == crate::settings::SettingClass::Security,
            live: spec.live,
            rev: 0,
        }
    }

    #[test]
    fn registry_keys_match_the_settings_set_enum() {
        assert_eq!(KEYS, crate::settings::keys().as_slice());
        assert_eq!(KEY.ty, Ty::Enum(KEYS));
    }

    #[test]
    fn set_binds_one_value_per_call() {
        assert_eq!(
            set_of(json!({"key": "dev.command", "text": "npm run dev"})),
            Ok(SettingSet {
                project: ProjectId(3),
                layer: SettingsLayer::Project,
                key: "dev.command".into(),
                value: Some(json!("npm run dev")),
                rev: None,
            })
        );
        assert_eq!(
            set_of(
                json!({"key": "session.compact_at", "clear": true, "layer": "app", "rev": 12, "project": 5})
            ),
            Ok(SettingSet {
                project: ProjectId(5),
                layer: SettingsLayer::App,
                key: "session.compact_at".into(),
                value: None,
                rev: Some(12),
            })
        );
        for input in [
            json!({"key": "dev.command"}),
            json!({"key": "dev.command", "clear": false}),
            json!({"key": "dev.command", "text": "a", "number": 3}),
            json!({"key": "dev.command", "text": "a", "clear": true}),
        ] {
            let err = set_of(input.clone()).expect_err("ambiguous");
            assert_eq!(err.code, SurfaceErrorCode::BadInput, "{input}");
        }
    }

    #[test]
    fn misspelled_keys_fail_the_input_schema() {
        for key in [
            "Workspace.Grant",
            "workspace.grant ",
            "workspace_grant",
            "workspace.grant\u{0}",
            "WORKSPACE.GRANT",
        ] {
            let input = json!({"key": key, "text": "write"});
            let err = super::super::catalogue::validate_act(&ACTIONS[0], &input)
                .expect_err("not in the enum");
            assert_eq!(err.code, SurfaceErrorCode::BadInput, "{key:?}");
        }
    }

    #[test]
    fn settings_render() {
        let view = SettingsView {
            project: ProjectId(3),
            rev: 12,
            rows: vec![
                row(
                    DEV_COMMAND,
                    json!("cargo run -p forge-app"),
                    SettingSource::Project,
                ),
                row(VERIFY_COMMANDS, json!([]), SettingSource::Default),
                row(PAIR_DEFAULT, json!("none"), SettingSource::Default),
                row(COMPACT_AT, json!(80), SettingSource::App),
                row(WORKSPACE_GRANT, json!("none"), SettingSource::Default),
            ],
        };
        let read = (RESOURCES[0].render)(
            settings(SettingsReply::View(view)),
            &json!({}),
            &agent_ctx(),
        )
        .expect("render");
        let set = |old: Option<Value>, new: Option<Value>, ctx: &RenderCtx| {
            let input = if ctx.caller.is_some() {
                json!({"key": DEV_COMMAND, "clear": true})
            } else {
                json!({"key": DEV_COMMAND, "clear": true, "layer": "project", "project": 5})
            };
            let out = (ACTIONS[0].render)(
                settings(SettingsReply::Set {
                    key: DEV_COMMAND.into(),
                    old,
                    new,
                    rev: 13,
                }),
                &input,
                ctx,
            )
            .expect("render");
            format!("{}\nundo: {}", out.text, out.undo.unwrap_or_default())
        };
        let texts = [
            read.text,
            set(
                Some(json!("cargo run -p forge-app")),
                Some(json!("npm run dev")),
                &agent_ctx(),
            ),
            set(None, Some(json!("npm run dev")), &agent_ctx()),
            set(Some(json!("npm run dev")), None, &agent_ctx()),
            set(Some(json!("npm run dev")), None, &person_ctx()),
        ];
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn set_answers_with_an_undo_call() {
        for (old, field) in [
            (json!(["cargo test"]), r#""list": ["cargo test"]"#),
            (json!(80), r#""number": 80"#),
            (json!("say \"hi\""), r#""text": "say \"hi\"""#),
        ] {
            let out = (ACTIONS[0].render)(
                settings(SettingsReply::Set {
                    key: COMPACT_AT.into(),
                    old: Some(old),
                    new: Some(json!(60)),
                    rev: 2,
                }),
                &json!({"key": COMPACT_AT, "number": 60}),
                &agent_ctx(),
            )
            .expect("render");
            assert_eq!(
                out.undo.as_deref(),
                Some(
                    format!(
                        r#"forge_do("settings.set", {{"key": "session.compact_at", {field}}})"#
                    )
                    .as_str()
                )
            );
        }
    }

    #[test]
    fn settings_errors_teach() {
        let errors = [
            SettingsError::UnknownKey {
                key: "dev.cmd".into(),
                known: KEYS.iter().map(|k| (*k).to_owned()).collect(),
            },
            SettingsError::WrongKind {
                key: COMPACT_AT.into(),
                expected: crate::settings::expected(setting(COMPACT_AT).expect("key")),
            },
            SettingsError::PeopleOnly {
                key: WORKSPACE_GRANT.into(),
                why: "workspace.grant is a security setting; only people can change it".into(),
            },
            SettingsError::Stale { current: 14 },
            SettingsError::LayerNotAllowed {
                key: WORKSPACE_GRANT.into(),
            },
        ];
        let texts: Vec<String> = errors
            .into_iter()
            .map(|err| {
                (ACTIONS[0].render)(
                    settings(SettingsReply::Refused(err)),
                    &json!({"key": COMPACT_AT, "number": 60}),
                    &agent_ctx(),
                )
                .map_or_else(|e| e.to_text(), |o| o.text)
            })
            .collect();
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn set_undo_repeats_the_asked_layer_and_project_without_placeholders() {
        let out = (ACTIONS[0].render)(
            settings(SettingsReply::Set {
                key: DEV_COMMAND.into(),
                old: None,
                new: Some(json!("npm run dev")),
                rev: 13,
            }),
            &json!({"key": DEV_COMMAND, "text": "npm run dev\nsecond", "layer": "app", "project": 7}),
            &person_ctx(),
        )
        .expect("render");
        assert_eq!(
            out.undo.as_deref(),
            Some(
                r#"forge_do("settings.set", {"key": "dev.command", "clear": true, "layer": "app", "project": 7})"#
            )
        );
        assert!(!out.text.contains('\n'), "{}", out.text);
    }

    #[test]
    fn changed_event_names_key_place_and_rev() {
        let event = |payload: Value| Event {
            seq: EventSeq(1),
            topic: Topic::project(ProjectId(3)),
            kind: HUB_CHANGED.into(),
            payload,
            at_ms: 0,
        };
        assert_eq!(
            render_changed_event(&event(
                json!({"project": 3, "key": "dev.command", "rev": 13})
            ))
            .as_deref(),
            Some("settings: dev.command changed in project 3 (rev 13)")
        );
        assert_eq!(
            render_changed_event(&event(json!({"key": "dev.command", "rev": 14}))).as_deref(),
            Some("settings: dev.command changed in the app layer (rev 14)")
        );
    }

    #[test]
    fn wrong_replies_are_internal_errors() {
        let err = (ACTIONS[0].render)(Reply::Pong, &json!({}), &agent_ctx()).expect_err("wrong");
        assert_eq!(err.code, SurfaceErrorCode::Internal);
    }
}
