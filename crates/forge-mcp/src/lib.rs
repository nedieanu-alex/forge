//! MCP server (`forge mcp-serve`, stdio) and MCP client registry for user servers.

mod rpc;
mod tools;

pub use rpc::{
    LATEST_PROTOCOL_VERSION, MAX_FRAME_BYTES, SUPPORTED_PROTOCOL_VERSIONS, ServeError,
    ServerConfig, serve,
};
pub use tools::{
    BoxFuture, DEFAULT_MAX_WAIT_S, DEFAULT_WAIT_BUDGET_S, ToolBackend, ToolError,
    clamp_wait_budget, head_call_from_tool, reply_text,
};
