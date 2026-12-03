//! `forge index`: a console client for the daemon-owned local code index.

use std::process::ExitCode;

use anyhow::Context as _;
use forge_core::ProjectId;
use forge_core::index::{IndexCall, IndexReply};
use forge_daemon::client::Client;
use forge_paths::DataDir;

use crate::cli::IndexCommand;

/// Run one index command against the daemon. The caller attaches the parent console first.
pub fn run_index(data: &DataDir, command: &IndexCommand) -> anyhow::Result<ExitCode> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    runtime.block_on(run_async(data, command))
}

async fn run_async(data: &DataDir, command: &IndexCommand) -> anyhow::Result<ExitCode> {
    let client = Client::connect(data, "forge-index-cli")
        .await
        .context("cannot connect to the Forge daemon")?;
    match command {
        IndexCommand::Status => print_reply(client.index(IndexCall::Status).await?.result),
        IndexCommand::Install {
            dest,
            confirm_system_drive,
        } => {
            let planned = client
                .index(IndexCall::InstallPlan { dest: dest.clone() })
                .await?
                .result
                .map_err(|err| anyhow::anyhow!(err.to_string()))?;
            let IndexReply::Plan { plan } = planned else {
                anyhow::bail!("the daemon answered InstallPlan with the wrong reply");
            };
            println!("{}", serde_json::to_string_pretty(&plan)?);
            print_reply(
                client
                    .index(IndexCall::Install {
                        dest: dest.clone(),
                        version: plan.version,
                        c_confirmed: *confirm_system_drive,
                    })
                    .await?
                    .result,
            )
        }
        IndexCommand::Sync { project } => print_reply(
            client
                .index(IndexCall::Refresh {
                    project: ProjectId(*project),
                    full: false,
                })
                .await?
                .result,
        ),
        IndexCommand::Explore { query } => {
            let query = forge_core::index::ExploreQuery::new(query.clone())
                .map_err(|err| anyhow::anyhow!(err.to_string()))?;
            print_reply(client.index(IndexCall::Explore { query }).await?.result)
        }
    }
}

fn print_reply(
    result: Result<IndexReply, forge_core::index::IndexError>,
) -> anyhow::Result<ExitCode> {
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
