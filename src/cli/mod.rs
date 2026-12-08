mod check;
mod mcp;
mod serve;

use std::{
    io::{self, Write},
    path::PathBuf,
};

use crate::{
    memory::{self, Embedder, Match, Memory, NoteStore},
    models::{Bge, GteRerank},
    storage::LanceStore,
};
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

const DISPLAY_LIMIT: usize = 5;
const LIST_LIMIT: usize = 20;

#[derive(Parser)]
#[command(name = "fmn", version, about)]
struct Cli {
    /// Local directory for the embedded LanceDB store.
    /// [default: forgetmenot/memories in the user data directory]
    #[arg(long, global = true, env = "FMN_DB")]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save a note and print its ID.
    Remember {
        /// Your identifier for the text this note came from. Recall returns it.
        #[arg(long, value_parser = non_blank)]
        source: Option<String>,
        note: String,
    },
    /// Delete notes by source or by ID and print how many it removed.
    Forget {
        /// Delete every note saved with this source.
        #[arg(long, value_parser = non_blank, required_unless_present = "id", conflicts_with = "id")]
        source: Option<String>,
        /// Delete the note with this ID.
        #[arg(long, value_parser = non_blank)]
        id: Option<String>,
    },
    /// List saved notes, newest first, or list the distinct sources.
    List {
        /// Only list notes saved with this source.
        #[arg(long, value_parser = non_blank, conflicts_with = "sources")]
        source: Option<String>,
        /// The most notes to list.
        #[arg(long, default_value_t = LIST_LIMIT, conflicts_with = "sources")]
        limit: usize,
        /// List each distinct source with its note count instead of notes.
        #[arg(long)]
        sources: bool,
    },
    /// Find up to five notes related to the query.
    Recall {
        /// Rerank the nearest 20 candidates with GTE ModernBERT Base INT8.
        #[arg(long)]
        rerank: bool,
        query: String,
    },
    /// Serve a local web page that draws the notes.
    Visualise {
        /// Port on 127.0.0.1. Use 0 to let the system choose.
        #[arg(long, default_value_t = 8765)]
        port: u16,
    },
    /// Serve the notes to coding agents over MCP at http://127.0.0.1:<port>/mcp.
    Mcp {
        /// Port on 127.0.0.1. Use 0 to let the system choose.
        #[arg(long, default_value_t = 8766, conflicts_with = "stdio")]
        port: u16,
        /// Talk MCP on standard input and output instead of HTTP.
        #[arg(long)]
        stdio: bool,
    },
    /// Print the database directory that the other commands use.
    Path,
    #[command(hide = true)]
    ModelCheck,
    #[command(hide = true)]
    Candidates {
        #[arg(long)]
        rerank: bool,
        query: String,
    },
}

/// The store location when `--db` and `FMN_DB` are not set.
fn default_db() -> Result<PathBuf> {
    let data = dirs::data_dir().context("find the user data directory. Use --db to choose one")?;
    Ok(data.join("forgetmenot").join("memories"))
}

pub async fn run() -> Result<()> {
    let cli = Cli::parse();
    let db = match cli.db {
        Some(db) => db,
        None => default_db()?,
    };
    if let Command::Path = cli.command {
        writeln!(io::stdout().lock(), "{}", db.display())?;
        return Ok(());
    }
    if let Command::Mcp { port, stdio } = cli.command {
        return if stdio {
            mcp::stdio(db).await
        } else {
            mcp::run(db, port).await
        };
    }
    let store = LanceStore::new(db);
    match cli.command {
        Command::Remember { source, note } => {
            let id = Memory::new(Bge::load()?, store)
                .remember(&note, source.as_deref())
                .await?;
            writeln!(io::stdout().lock(), "{id}")?;
        }
        Command::Forget { source, id } => {
            // Deleting needs no model, so skip loading BGE.
            let removed = match (source, id) {
                (Some(source), _) => store.forget(&source).await?,
                (None, Some(id)) => store.forget_id(&id).await?,
                (None, None) => unreachable!("clap requires a target"),
            };
            writeln!(io::stdout().lock(), "{removed}")?;
        }
        Command::List {
            source,
            limit,
            sources,
        } => {
            // Listing needs no model, so skip loading BGE.
            if sources {
                print_json(&store.sources().await?)?;
            } else {
                print_json(&store.list(source.as_deref(), limit).await?)?;
            }
        }
        Command::Recall { rerank, query } => {
            let mut matches = recall(&Memory::new(Bge::load()?, store), &query, rerank).await?;
            matches.truncate(DISPLAY_LIMIT);
            print_json(&matches)?;
        }
        Command::Visualise { port } => serve::run(Memory::new(Bge::load()?, store), port).await?,
        Command::Path | Command::Mcp { .. } => unreachable!("handled before the store opens"),
        Command::ModelCheck => print_json(&check::run(Bge::load()?, GteRerank::load)?)?,
        Command::Candidates { rerank, query } => {
            let memory = Memory::new(Bge::load()?, store);
            print_json(&recall(&memory, &query, rerank).await?)?
        }
    }
    Ok(())
}

fn non_blank(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("source cannot be empty".into());
    }
    Ok(value.to_owned())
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
        memory::rerank(&mut GteRerank::load()?, query, &mut matches)?;
    }
    Ok(matches)
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}
