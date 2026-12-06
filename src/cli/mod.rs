mod check;

use std::{
    io::{self, Write},
    path::PathBuf,
};

use crate::{
    memory::{self, Embedder, Match, Memory, NoteStore},
    models::{Bge, HsRerank},
    storage::LanceStore,
};
use anyhow::Result;
use clap::{Parser, Subcommand};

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

pub async fn run() -> Result<()> {
    let cli = Cli::parse();
    let store = LanceStore::new(cli.db);
    match cli.command {
        Command::Remember { note } => {
            let id = Memory::new(Bge::load()?, store).remember(&note).await?;
            writeln!(io::stdout().lock(), "{id}")?;
        }
        Command::Recall { rerank, query } => {
            let mut matches = recall(&Memory::new(Bge::load()?, store), &query, rerank).await?;
            matches.truncate(DISPLAY_LIMIT);
            print_json(&matches)?;
        }
        Command::ModelCheck => print_json(&check::run(Bge::load()?, HsRerank::load)?)?,
        Command::Candidates { rerank, query } => {
            let memory = Memory::new(Bge::load()?, store);
            print_json(&recall(&memory, &query, rerank).await?)?
        }
    }
    Ok(())
}

/// Finds candidates and, on request, reranks them. The reranker only loads
/// when there is something to rerank.
async fn recall(
    memory: &Memory<impl Embedder, impl NoteStore>,
    query: &str,
    rerank: bool,
) -> Result<Vec<Match>> {
    let mut matches = memory.recall(query).await?;
    if rerank && !matches.is_empty() {
        memory::rerank(&mut HsRerank::load()?, query, &mut matches)?;
    }
    Ok(matches)
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}
