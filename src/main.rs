use clap::Parser;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    let cli = aishell::cli::Cli::parse();
    aishell::cli::dispatch(cli).await?;

    Ok(())
}
