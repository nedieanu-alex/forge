//! The seven Hydra tools exposed over MCP, and their conversion to `HeadCall`.

use std::pin::Pin;

use forge_core::hydra::{HeadCall, HeadReply, WaitHeads};
use serde::Deserialize;
use serde_json::{Value, json};

/// Default `subagent_wait` budget in seconds.
pub const DEFAULT_WAIT_BUDGET_S: u32 = 45;
/// Default upper bound for one wait call. Codex's default tool timeout is 60 seconds;
/// this keeps one call below it so a timeout means "still running", not a dead tool call.
pub const DEFAULT_MAX_WAIT_S: u32 = 55;

/// A boxed future, so the backend trait stays object safe without an async-trait crate.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The transport-independent head-service boundary used by the MCP server.
pub trait ToolBackend: Send {
    /// Forward one head call.
    fn heads<'a>(&'a self, call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>>;
}

/// A backend or tool-input failure shown to the calling agent as a tool error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ToolError {
    message: String,
}

impl ToolError {
    /// Build an error from text safe to show the lead engine.
    pub fn new(message: impl Into<String>) -> Self {
        ToolError {
            message: message.into(),
        }
    }

    /// The error text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Clamp one requested wait budget to the configured per-tool ceiling.
pub fn clamp_wait_budget(requested: Option<u32>, max_wait_s: u32) -> u32 {
    requested.unwrap_or(DEFAULT_WAIT_BUDGET_S).min(max_wait_s)
}

/// Build the `tools/list` result. The pair comes from the daemon on every call so role
/// choices cannot drift from the session binding.
pub async fn tools_list<B: ToolBackend>(backend: &B) -> Result<Value, ToolError> {
    let reply = backend.heads(HeadCall::List).await?;
    let HeadReply::Listed(view) = reply else {
        return Err(ToolError::new(
            "head service answered List with the wrong reply",
        ));
    };
    let roles = view
        .pair
        .map(|pair| {
            pair.roles
                .into_iter()
                .map(|role| (role.id.as_str().to_owned(), role.label, role.access))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok(json!({ "tools": tool_schemas(&roles) }))
}

fn tool_schemas(roles: &[(String, String, forge_core::hydra::Access)]) -> Vec<Value> {
    let role_enum = roles
        .iter()
        .map(|(id, _, _)| Value::String(id.clone()))
        .collect::<Vec<_>>();
    let role_descriptions = roles
        .iter()
        .map(|(id, label, access)| {
            let access = match access {
                forge_core::hydra::Access::Edit => "edit",
                forge_core::hydra::Access::ReadOnly => "read-only",
            };
            format!("{id}: {label} ({access})")
        })
        .collect::<Vec<_>>()
        .join("; ");
    let mut role_schema = json!({
        "type": "string",
        "description": format!("Role to bind. {role_descriptions}"),
    });
    if !role_enum.is_empty() {
        role_schema["enum"] = Value::Array(role_enum);
    }

    vec![
        json!({
            "name": "subagent_create",
            "description": "Create a subagent and start its first turn. The pair binding chooses its runner and settings.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["role", "brief"],
                "properties": {
                    "role": role_schema,
                    "brief": {"type": "string", "description": "Complete task brief for the subagent."},
                    "name": {"type": "string", "description": "Optional short display name."}
                }
            }
        }),
        json!({
            "name": "subagent_wait",
            "description": "Wait for selected subagents to leave the running state. If it times out, call it again.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "ids": {"type": "array", "items": {"type": "integer"}, "description": "Subagent ids to wait for; omit for all live subagents."},
                    "mode": {"type": "string", "enum": ["any", "all"], "description": "Return after the first settled subagent or after all settle."},
                    "budget_s": {"type": "integer", "minimum": 1, "description": "Maximum seconds to wait; capped by the server."}
                }
            }
        }),
        json!({
            "name": "subagent_send",
            "description": "Send a message to one subagent, resuming it when it is paused or queueing it while running.",
            "inputSchema": object_schema(&["head", "message"], json!({
                "head": {"type": "integer", "description": "Subagent id."},
                "message": {"type": "string", "description": "Message to deliver."}
            }))
        }),
        json!({
            "name": "subagent_list",
            "description": "List this lead's subagents and their current phases.",
            "inputSchema": object_schema(&[], json!({}))
        }),
        json!({
            "name": "subagent_interrupt",
            "description": "Interrupt a running subagent. Its work so far is committed and it can be resumed with send.",
            "inputSchema": object_schema(&["head"], json!({
                "head": {"type": "integer", "description": "Subagent id."}
            }))
        }),
        json!({
            "name": "subagent_close",
            "description": "Close one settled or interrupted subagent. Unmerged work is kept unless discard is true.",
            "inputSchema": object_schema(&["head"], json!({
                "head": {"type": "integer", "description": "Subagent id."},
                "discard": {"type": "boolean", "description": "Delete the unmerged branch instead of keeping it recoverable."}
            }))
        }),
        json!({
            "name": "subagent_merge",
            "description": "Merge one settled subagent's diff into the lead working tree as uncommitted changes.",
            "inputSchema": object_schema(&["head"], json!({
                "head": {"type": "integer", "description": "Subagent id."}
            }))
        }),
    ]
}

fn object_schema(required: &[&str], properties: Value) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": required,
        "properties": properties,
    })
}

/// Convert one MCP `tools/call` payload to the typed head call. Every string is parsed
/// here at the protocol boundary; inside the server only `HeadCall` exists.
pub fn head_call_from_tool(
    name: &str,
    arguments: Value,
    max_wait_s: u32,
) -> Result<HeadCall, ToolError> {
    match name {
        "subagent_create" => {
            let args: CreateArgs = parse_args(arguments)?;
            Ok(HeadCall::Create(forge_core::hydra::CreateHead {
                role: args.role,
                brief: args.brief,
                name: args.name,
            }))
        }
        "subagent_wait" => {
            let args: WaitArgs = parse_args(arguments)?;
            Ok(HeadCall::Wait(WaitHeads {
                ids: args.ids,
                mode: args.mode.unwrap_or(forge_core::hydra::WaitMode::All),
                budget_s: Some(clamp_wait_budget(args.budget_s, max_wait_s)),
            }))
        }
        "subagent_send" => {
            let args: HeadMessageArgs = parse_args(arguments)?;
            Ok(HeadCall::Send {
                head: args.head,
                message: args.message,
            })
        }
        "subagent_list" => {
            let _: EmptyArgs = parse_args(arguments)?;
            Ok(HeadCall::List)
        }
        "subagent_interrupt" => {
            let args: HeadArgs = parse_args(arguments)?;
            Ok(HeadCall::Interrupt { head: args.head })
        }
        "subagent_close" => {
            let args: CloseArgs = parse_args(arguments)?;
            Ok(HeadCall::Close {
                head: args.head,
                discard: args.discard,
            })
        }
        "subagent_merge" => {
            let args: HeadArgs = parse_args(arguments)?;
            Ok(HeadCall::Merge { head: args.head })
        }
        _ => Err(ToolError::new(format!("unknown tool {name:?}"))),
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(arguments: Value) -> Result<T, ToolError> {
    serde_json::from_value(arguments)
        .map_err(|err| ToolError::new(format!("invalid tool arguments: {err}")))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateArgs {
    role: forge_core::hydra::RoleId,
    brief: String,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitArgs {
    ids: Option<Vec<forge_core::hydra::HeadId>>,
    mode: Option<forge_core::hydra::WaitMode>,
    budget_s: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeadArgs {
    head: forge_core::hydra::HeadId,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeadMessageArgs {
    head: forge_core::hydra::HeadId,
    message: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseArgs {
    head: forge_core::hydra::HeadId,
    #[serde(default)]
    discard: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

/// Render a successful head reply as the text payload lead engines can consume.
pub fn reply_text(reply: &HeadReply) -> Result<String, ToolError> {
    let mut value = serde_json::to_value(reply)
        .map_err(|err| ToolError::new(format!("cannot encode the head reply: {err}")))?;
    if let HeadReply::Waited(wait) = reply
        && wait.timed_out
        && let Value::Object(object) = &mut value
    {
        object.insert(
            "message".to_owned(),
            json!("still running; call subagent_wait again"),
        );
    }
    serde_json::to_string(&value)
        .map_err(|err| ToolError::new(format!("cannot encode the head reply: {err}")))
}
