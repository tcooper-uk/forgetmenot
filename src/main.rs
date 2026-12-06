mod cli;
mod memory;
mod models;
mod storage;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cli::run().await
}
