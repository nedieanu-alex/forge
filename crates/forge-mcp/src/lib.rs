//! MCP server (`forge mcp-serve`, stdio) and MCP client registry for user servers.

mod browser_tools;
mod rpc;
mod tools;

pub use rpc::{
    LATEST_PROTOCOL_VERSION, MAX_FRAME_BYTES, SUPPORTED_PROTOCOL_VERSIONS, ServeError,
    ServerConfig, serve,
};
pub use browser_tools::{browser_call_from_tool, browser_reply_value, browser_tool_schema};
pub use tools::{
    BoxFuture, DEFAULT_MAX_WAIT_S, DEFAULT_WAIT_BUDGET_S, ToolBackend, ToolError,
    clamp_wait_budget, explore_call_from_tool, explore_text, head_call_from_tool, index_error_text,
    reply_text,
};
