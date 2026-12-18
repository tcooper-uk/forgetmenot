//! Note store implementations.

mod documents;
mod lance;

use std::{fs::File, path::Path};

use anyhow::{Context, Result};

use crate::memory::Scope;

pub use documents::DocumentStore;
pub use lance::LanceStore;

async fn connect(path: &Path) -> Result<lancedb::Connection> {
    let absolute = std::path::absolute(path)?;
    let uri = absolute
        .to_str()
        .context("database path must be valid UTF-8")?;
    lancedb::connect(uri)
        .execute()
        .await
        .with_context(|| format!("open database at {}", absolute.display()))
}

fn scope_key(scope: &Scope) -> String {
    match scope {
        Scope::Global => "global".into(),
        Scope::Project { id } => format!("project:{id}"),
    }
}

fn scope_from_key(key: &str) -> Result<Scope> {
    if key == "global" {
        return Ok(Scope::Global);
    }
    let id = key
        .strip_prefix("project:")
        .context("invalid stored scope")?;
    Ok(Scope::Project { id: id.to_owned() })
}

fn sql_text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Serializes writes that read a database version before changing it.
async fn writer_lock(path: &Path) -> Result<File> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || -> std::io::Result<File> {
        std::fs::create_dir_all(&path)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join("fmn-write.lock"))?;
        lock.lock()?;
        Ok(lock)
    })
    .await?
    .context("lock the database for writing")
}
