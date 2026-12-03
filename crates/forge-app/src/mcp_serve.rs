//! `forge mcp-serve`: the per-lead-turn MCP endpoint spoken over stdio.

use std::process::ExitCode;

use anyhow::Context as _;
use forge_core::hydra::{HeadCall, HeadCap, HeadReply};
use forge_daemon::client::Client;
use forge_mcp::{BoxFuture, ServerConfig, ToolBackend, ToolError};
use forge_paths::DataDir;

/// Run the MCP server until the engine closes stdin. This function never attaches a
/// console and writes only protocol frames to stdout.
pub fn run_mcp_serve(data: &DataDir, cap: &str, max_wait_s: u32) -> anyhow::Result<ExitCode> {
    let cap = HeadCap::try_from(cap).context("invalid --cap")?;
    if max_wait_s == 0 {
        anyhow::bail!("--max-wait-s must be at least 1");
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    runtime.block_on(run_async(data, cap, max_wait_s))?;
    Ok(ExitCode::SUCCESS)
}

async fn run_async(data: &DataDir, cap: HeadCap, max_wait_s: u32) -> anyhow::Result<()> {
    let client = Client::connect(data, "forge-mcp")
        .await
        .context("cannot connect to the Forge daemon")?;
    tracing::debug!(
        pid = client.daemon_pid(),
        "mcp server connected to the daemon"
    );
    let backend = DaemonBackend { client, cap };
    let io = tokio::io::join(tokio::io::stdin(), tokio::io::stdout());
    forge_mcp::serve(io, backend, ServerConfig { max_wait_s })
        .await
        .context("mcp stdio failed")?;
    tracing::debug!("mcp server stdin closed");
    Ok(())
}

struct DaemonBackend {
    client: Client,
    cap: HeadCap,
}

impl ToolBackend for DaemonBackend {
    fn heads<'a>(&'a self, call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>> {
        Box::pin(async move {
            self.client
                .heads(Some(self.cap.clone()), None, call)
                .await
                .map_err(|err| ToolError::new(err.to_string()))
        })
    }
}
