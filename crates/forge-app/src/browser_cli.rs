//! `forge browser`: a console client for daemon-owned agent-browser state and installs.

use std::process::ExitCode;

use anyhow::Context as _;
use forge_core::SessionId;
use forge_core::browser::BrowserError;
use forge_core::ipc_browser::{
    BrowserAdmin, BrowserAdminReply, BrowserRequest, BrowserServiceReply,
};
use forge_daemon::client::Client;
use forge_paths::DataDir;

use crate::cli::BrowserCommand;

/// Run one browser command against the daemon. The caller attaches the parent console first.
pub fn run_browser(data: &DataDir, command: &BrowserCommand) -> anyhow::Result<ExitCode> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    runtime.block_on(run_async(data, command))
}

async fn run_async(data: &DataDir, command: &BrowserCommand) -> anyhow::Result<ExitCode> {
    let client = Client::connect(data, "forge-browser-cli")
        .await
        .context("cannot connect to the Forge daemon")?;
    match command {
        BrowserCommand::Status => {
            print_reply(client.browser(None, BrowserRequest::Status).await?.result)
        }
        BrowserCommand::Install {
            dest,
            confirm_system_drive,
            session,
        } => {
            let planned = client
                .browser(
                    None,
                    BrowserRequest::Admin(BrowserAdmin::InstallPlan { dest: dest.clone() }),
                )
                .await?
                .result
                .map_err(|err| anyhow::anyhow!(err.to_string()))?;
            let BrowserServiceReply::Admin {
                reply: BrowserAdminReply::Plan { version, .. },
            } = planned
            else {
                anyhow::bail!("the daemon answered InstallPlan with the wrong reply");
            };
            print_reply(
                client
                    .browser(
                        None,
                        BrowserRequest::Admin(BrowserAdmin::Install {
                            dest: dest.clone(),
                            version,
                            c_confirmed: *confirm_system_drive,
                            session: session.map(SessionId),
                        }),
                    )
                    .await?
                    .result,
            )
        }
    }
}

fn print_reply(result: Result<BrowserServiceReply, BrowserError>) -> anyhow::Result<ExitCode> {
    match result {
        Ok(reply) => {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => {
            eprintln!("{err}");
            Ok(ExitCode::FAILURE)
        }
    }
}
