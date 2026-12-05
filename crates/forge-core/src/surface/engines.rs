use serde_json::{Value, json};

use super::catalogue::{ReadFormat, age, cut, input_project, snake, unexpected_reply};
use super::error::{SurfaceError, SurfaceErrorCode};
use super::exposure::Exposure;
use super::schema::{Prop, Schema, Ty};
use super::sessions::{PROJECT, TEXT_CAP_BYTES};
use super::spec::{ActionSpec, BindCtx, EventSpec, ReadOutcome, RenderCtx, ResourceSpec, Scope};
use crate::ProjectId;
use crate::acp::{AcpAgentInfo, AgentId, AgentState, ConfigOption};
use crate::agent::ModelChoice;
use crate::ipc::{EngineInfo, Reply, Request};

pub const FEATURE: &str = "engines";
pub const ENGINES: &str = "engines";
pub const ENGINE_OPTIONS: &str = "engine.options";

pub const EXPOSE_ENGINES: Exposure = Exposure::Resource(ENGINES);
pub const EXPOSE_OPTIONS: Exposure = Exposure::Resource(ENGINE_OPTIONS);

pub const LATER: &[&str] = &[];

const MODELS_SHOWN: usize = 6;
const VALUES_SHOWN: usize = 8;
const NAME_CHARS: usize = 40;
const DETAIL_CHARS: usize = 80;
const MORE_LINE_BYTES: usize = 64;

pub static ACTIONS: [ActionSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];

pub static RESOURCES: [ResourceSpec; 2] = [
    ResourceSpec {
        id: ENGINES,
        feature: FEATURE,
        help: "engines and ACP agents on this PC: installed, version, models",
        scope: Scope::App,
        params: Schema::EMPTY,
        fields: &[
            "kind",
            "agent",
            "name",
            "installed",
            "version",
            "models",
            "state",
        ],
        bind: bind_engines,
        render: render_engines,
    },
    ResourceSpec {
        id: ENGINE_OPTIONS,
        feature: FEATURE,
        help: "an ACP agent's options: model, mode, effort",
        scope: Scope::App,
        params: Schema {
            props: &[
                Prop {
                    name: "agent",
                    ty: Ty::Str { max_len: 64 },
                    required: true,
                    help: "ACP agent id from engines, for example opencode",
                },
                PROJECT,
            ],
        },
        fields: &["id", "name", "category", "current", "values"],
        bind: bind_options,
        render: render_options,
    },
];

fn bind_engines(_params: &Value, _ctx: &BindCtx) -> Result<Request, SurfaceError> {
    Ok(Request::Engines)
}

fn agent_param(params: &Value) -> Result<AgentId, SurfaceError> {
    let asked = params
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or_default();
    AgentId::try_from(asked).map_err(|err| SurfaceError {
        code: SurfaceErrorCode::BadInput,
        message: format!("`{}` is not an agent id: {err}", cut(asked, 64)),
        valid: Vec::new(),
        example: Some(format!(
            "forge_read(\"{ENGINE_OPTIONS}\", {{\"agent\": \"opencode\"}})"
        )),
        next: Some(format!("forge_read(\"{ENGINES}\") lists the ACP agents")),
    })
}

fn bind_options(params: &Value, ctx: &BindCtx) -> Result<Request, SurfaceError> {
    let project = input_project(params).or((ctx.project != ProjectId(0)).then_some(ctx.project));
    Ok(Request::ReadAgentOptions {
        agent: agent_param(params)?,
        project,
    })
}

fn model_names(info: &EngineInfo) -> Vec<String> {
    if info.models.is_empty() {
        info.model_choices
            .iter()
            .filter_map(|choice| match choice {
                ModelChoice::Model { model } => Some(model.as_str().to_owned()),
                ModelChoice::Default | ModelChoice::Custom => None,
            })
            .collect()
    } else {
        info.models
            .iter()
            .map(|model| model.id.as_str().to_owned())
            .collect()
    }
}

fn list(items: &[String], shown: usize) -> String {
    let mut text = items
        .iter()
        .take(shown)
        .map(|item| cut(item, NAME_CHARS))
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > shown {
        text.push_str(&format!(", +{} more", items.len() - shown));
    }
    text
}

fn acp_state(installed: bool, state: &AgentState) -> String {
    match state {
        AgentState::NotInstalled { .. } => "not installed".to_owned(),
        _ if !installed => "not installed".to_owned(),
        AgentState::Ready => "installed · ready".to_owned(),
        AgentState::Unread => "installed · options not read yet".to_owned(),
        AgentState::NotSignedIn { methods } if methods.is_empty() => {
            "installed · not signed in".to_owned()
        }
        AgentState::NotSignedIn { methods } => format!(
            "installed · not signed in ({})",
            list(methods, VALUES_SHOWN)
        ),
        AgentState::Failed { message } => {
            format!("installed · failed: {}", cut(message, DETAIL_CHARS))
        }
    }
}

fn acp_title(acp: &AcpAgentInfo) -> String {
    format!("acp {} \"{}\"", acp.agent, cut(&acp.name, NAME_CHARS))
}

fn engine_line(info: &EngineInfo) -> String {
    if let Some(acp) = &info.acp {
        return format!(
            "{} · {}",
            acp_title(acp),
            acp_state(info.installed, &acp.state)
        );
    }
    let mut line = snake(&info.kind);
    if let Some(version) = &info.version {
        line.push(' ');
        line.push_str(&cut(version, NAME_CHARS));
    }
    if !info.installed {
        line.push_str(" · not installed");
        return line;
    }
    line.push_str(" · installed");
    let models = model_names(info);
    if !models.is_empty() {
        line.push_str(&format!(" · models {}", list(&models, MODELS_SHOWN)));
    }
    let efforts = info.models.first().map(|model| &model.efforts);
    if let Some(efforts) = efforts
        && let (Some(low), Some(high)) = (efforts.first(), efforts.last())
    {
        line.push_str(&format!(" · effort {}…{}", low.as_str(), high.as_str()));
    }
    line
}

fn engine_data(info: &EngineInfo) -> Value {
    json!({
        "kind": snake(&info.kind),
        "agent": info.acp.as_ref().map(|acp| acp.agent.as_str()),
        "name": info.acp.as_ref().map(|acp| acp.name.clone()),
        "installed": info.installed,
        "version": info.version,
        "models": model_names(info),
        "state": info.acp.as_ref().map(|acp| acp_state(info.installed, &acp.state)),
    })
}

fn render_engines(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Engines { engines, .. } = reply else {
        return Err(unexpected_reply(ENGINES));
    };
    let mut text = format!("{ENGINES} · rev {}", ctx.rev);
    let mut shown = 0;
    for info in &engines {
        let line = engine_line(info);
        if text.len() + 1 + line.len() > TEXT_CAP_BYTES - MORE_LINE_BYTES {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        shown += 1;
    }
    if shown < engines.len() {
        text.push_str(&format!(
            "\n… {} more; forge_read(\"{ENGINES}\", {{\"format\": \"json\"}})",
            engines.len() - shown
        ));
    }
    let data = json!({ "rows": engines.iter().map(engine_data).collect::<Vec<_>>() });
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

fn option_line(option: &ConfigOption) -> String {
    let values: Vec<String> = option.values.iter().map(|v| v.value.clone()).collect();
    format!(
        "{} \"{}\" = {} · {} choices: {}",
        cut(&option.id, NAME_CHARS),
        cut(&option.name, NAME_CHARS),
        cut(&option.current, NAME_CHARS),
        values.len(),
        list(&values, VALUES_SHOWN)
    )
}

fn render_options(
    reply: Reply,
    params: &Value,
    ctx: &RenderCtx,
) -> Result<ReadOutcome, SurfaceError> {
    let Reply::Engines { engines, .. } = reply else {
        return Err(unexpected_reply(ENGINE_OPTIONS));
    };
    let agent = agent_param(params)?;
    let Some((info, acp)) = engines.iter().find_map(|info| {
        info.acp
            .as_ref()
            .filter(|acp| acp.agent == agent)
            .map(|acp| (info, acp))
    }) else {
        return Err(SurfaceError {
            code: SurfaceErrorCode::NotFound,
            message: format!("no ACP agent `{agent}` on this PC"),
            valid: Vec::new(),
            example: None,
            next: Some(format!("forge_read(\"{ENGINES}\") lists the ACP agents")),
        });
    };
    let read = acp.options_read_at_ms.map_or_else(
        || "not read".to_owned(),
        |at| format!("read {} ago", age(ctx.now_ms, at)),
    );
    let mut text = format!(
        "{ENGINE_OPTIONS} · {} · {read} · rev {}",
        acp_title(acp),
        ctx.rev
    );
    if acp.options.is_empty() {
        text.push_str(&format!(
            "\nno options reported ({})",
            acp_state(info.installed, &acp.state)
        ));
    }
    for option in &acp.options {
        let line = option_line(option);
        if text.len() + 1 + line.len() > TEXT_CAP_BYTES - MORE_LINE_BYTES {
            text.push_str("\n… more: add {\"format\": \"json\"}");
            break;
        }
        text.push('\n');
        text.push_str(&line);
    }
    let data = json!({
        "agent": acp.agent.as_str(),
        "rows": acp.options.iter().map(|option| json!({
            "id": option.id,
            "name": option.name,
            "category": option.category,
            "current": option.current,
            "values": option.values.iter().map(|v| v.value.clone()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    if ReadFormat::of(params) == ReadFormat::Json {
        text = data.to_string();
    }
    Ok(ReadOutcome {
        text,
        data,
        rev: ctx.rev,
        more: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn caps() -> Value {
        json!({
            "streaming_text": true, "thinking": false, "tool_calls": true, "usage": true,
            "exact_cost": false, "resume": true, "plan_usage": false, "effort": true,
        })
    }

    fn engines() -> Vec<EngineInfo> {
        let rows = json!([
            {
                "kind": "claude", "command": "claude", "installed": true, "version": "2.1.280",
                "capabilities": caps(), "model_choices": [],
                "models": [
                    {"id": "opus", "name": "Opus", "efforts": ["low", "medium", "high", "xhigh", "max"]},
                    {"id": "sonnet", "name": "Sonnet"},
                    {"id": "haiku", "name": "Haiku"},
                ],
            },
            {
                "kind": "codex", "command": "codex", "installed": true, "version": "0.165.0",
                "capabilities": caps(),
                "model_choices": [
                    {"choice": "default"},
                    {"choice": "model", "model": "gpt-5.5"},
                    {"choice": "model", "model": "gpt-5.4"},
                ],
            },
            {
                "kind": "acp", "command": "opencode", "installed": true, "version": null,
                "capabilities": caps(), "model_choices": [],
                "acp": {
                    "agent": "opencode", "name": "OpenCode", "origin": "registry",
                    "state": {"state": "not_signed_in", "detail": {"methods": ["opencode-login"]}},
                    "options_read_at_ms": NOW - 180_000,
                    "options": [
                        {"id": "model", "name": "Model", "category": "model", "current": "sonnet",
                         "values": [{"value": "sonnet", "name": "Sonnet"}, {"value": "opus", "name": "Opus"}]},
                        {"id": "mode", "name": "Mode", "current": "build",
                         "values": [{"value": "build", "name": "Build"}, {"value": "plan", "name": "Plan"}]},
                    ],
                },
            },
            {
                "kind": "acp", "command": "devin", "installed": false, "version": null,
                "capabilities": caps(), "model_choices": [],
                "acp": {
                    "agent": "devin", "name": "Devin", "origin": "registry",
                    "state": {"state": "not_installed", "detail": {"runner": null}},
                },
            },
        ]);
        serde_json::from_value(rows).unwrap_or_else(|err| panic!("{err}"))
    }

    fn ctx() -> RenderCtx {
        RenderCtx {
            now_ms: NOW,
            rev: 9900,
            only_project: Some(ProjectId(3)),
            caller: None,
        }
    }

    fn read(index: usize, params: Value) -> String {
        let reply = Reply::Engines {
            engines: engines(),
            model_updates: true,
        };
        (RESOURCES[index].render)(reply, &params, &ctx()).map_or_else(|e| e.to_text(), |o| o.text)
    }

    #[test]
    fn engines_and_options_render() {
        let texts = [
            read(0, Value::Null),
            read(1, json!({"agent": "opencode"})),
            read(1, json!({"agent": "devin"})),
            read(1, json!({"agent": "nobody"})),
        ];
        insta::assert_snapshot!(texts.join("\n---\n"));
    }

    #[test]
    fn options_bind_checks_the_agent_id_and_defaults_the_project() {
        let ctx = BindCtx::project(ProjectId(3));
        assert_eq!(
            (RESOURCES[1].bind)(&json!({"agent": "opencode"}), &ctx),
            Ok(Request::ReadAgentOptions {
                agent: AgentId::try_from("opencode").unwrap_or_else(|e| panic!("{e}")),
                project: Some(ProjectId(3)),
            })
        );
        let app = BindCtx::project(ProjectId(0));
        assert!(matches!(
            (RESOURCES[1].bind)(&json!({"agent": "opencode"}), &app),
            Ok(Request::ReadAgentOptions { project: None, .. })
        ));
        let bad = (RESOURCES[1].bind)(&json!({"agent": "Open Code"}), &ctx);
        assert_eq!(bad.map_err(|e| e.code), Err(SurfaceErrorCode::BadInput));
        assert_eq!(
            (RESOURCES[0].bind)(&Value::Null, &ctx),
            Ok(Request::Engines)
        );
    }
}
