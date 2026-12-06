mod models;
mod storage;

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::Result;
use clap::{Parser, Subcommand};
use models::{Embedder, Input, Reranker};

const DISPLAY_LIMIT: usize = 5;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Local directory for the embedded LanceDB store.
    #[arg(long, global = true, default_value = "./memories")]
    db: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save a note and print its ID.
    Remember { note: String },
    /// Find up to five notes related to the query.
    Recall {
        /// Rerank the nearest 20 candidates with hs-rerank-1.
        #[arg(long)]
        rerank: bool,
        query: String,
    },
    #[command(hide = true)]
    ModelCheck,
    #[command(hide = true)]
    Candidates {
        #[arg(long)]
        rerank: bool,
        query: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Remember { note } => {
            let input = Input::Note(&note).encode()?;
            let vector = Embedder::load()?.embed(&input)?;
            let id = storage::remember(&cli.db, &note, vector).await?;
            writeln!(io::stdout().lock(), "{id}")?;
        }
        Command::Recall { rerank, query } => {
            let mut matches = recall(&cli.db, &query, rerank).await?;
            matches.truncate(DISPLAY_LIMIT);
            print_json(&matches)?;
        }
        Command::ModelCheck => print_json(&models::check()?)?,
        Command::Candidates { rerank, query } => {
            print_json(&recall(&cli.db, &query, rerank).await?)?
        }
    }
    Ok(())
}

async fn recall(path: &Path, query: &str, rerank: bool) -> Result<Vec<storage::Match>> {
    let input = Input::Query(query).encode()?;
    let Some(table) = storage::open_notes(path).await? else {
        return Ok(Vec::new());
    };
    let vector = Embedder::load()?.embed(&input)?;
    let mut matches = storage::candidates(&table, &vector).await?;

    if rerank && !matches.is_empty() {
        let mut model = Reranker::load()?;
        for candidate in &mut matches {
            candidate.rerank_score = Some(model.score(query, &candidate.text)?);
        }
        // A stable sort preserves cosine order when the logits tie.
        matches.sort_by(|left, right| {
            right
                .rerank_score
                .expect("candidate scored")
                .total_cmp(&left.rerank_score.expect("candidate scored"))
        });
    }
    Ok(matches)
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}
