use clap::Parser;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = forge_bench::cli::Cli::parse();
    forge_bench::cli::execute(cli).await?;
    Ok(())
}
