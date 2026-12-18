use std::{
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use serde::Deserialize;

use super::{LIST_LIMIT, notes::ScopeArgs, print_json};
use crate::{
    memory::{DocumentInfo, Embedder, Kind, Memory, NewNote, NoteMetadata, NoteStore},
    models::Bge,
    storage::{DocumentStore, LanceStore},
};

#[derive(Args)]
pub(super) struct DocumentOptions {
    /// Path to the separate document database.
    #[arg(long, global = true, env = "FMN_DOCUMENTS_DB")]
    documents_db: Option<PathBuf>,
    /// Disable FMN-owned documents and their MCP tools.
    #[arg(long, global = true, env = "FMN_NO_DOCUMENTS")]
    no_documents: bool,
}

impl DocumentOptions {
    pub(super) fn access(self, notes_db: &Path) -> DocumentAccess {
        DocumentAccess {
            options: self,
            notes_db: notes_db.to_owned(),
        }
    }
}

pub(super) struct DocumentAccess {
    options: DocumentOptions,
    notes_db: PathBuf,
}

impl DocumentAccess {
    pub(super) fn enabled(&self) -> bool {
        !self.options.no_documents
    }

    pub(super) fn store(&self) -> Result<DocumentStore> {
        ensure!(self.enabled(), "FMN-owned documents are disabled");
        let notes = database_path(&self.notes_db)?;
        let path = match &self.options.documents_db {
            Some(path) => database_path(path)?,
            None => {
                let mut name = notes
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("memories"))
                    .to_owned();
                name.push(".documents");
                database_path(&notes.with_file_name(name))?
            }
        };
        ensure!(
            path != notes,
            "documents and notes require separate database paths"
        );
        Ok(DocumentStore::new(path))
    }
}

fn database_path(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    absolute.canonicalize().or_else(|_| {
        if let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name())
            && let Ok(parent) = parent.canonicalize()
        {
            return Ok(parent.join(name));
        }
        Ok(absolute)
    })
}

#[derive(Subcommand)]
pub(super) enum DocumentAction {
    /// Save a Markdown document and return its ID, URI, and first revision.
    Create {
        #[arg(long)]
        title: String,
        #[command(flatten)]
        scope: ScopeArgs,
        /// Read Markdown from this file. Use - for standard input.
        file: PathBuf,
    },
    /// Save the next revision of a Markdown document.
    Update {
        id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        title: Option<String>,
        /// Read Markdown from this file. Use - for standard input.
        file: PathBuf,
    },
    /// Read a document by ID or source URI, optionally at a specific revision.
    Read {
        id: String,
        #[arg(long)]
        revision: Option<u64>,
    },
    /// Delete an unlinked document and all its revisions.
    Delete { id: String },
    /// List documents, newest first, without loading their Markdown.
    List {
        #[command(flatten)]
        scope: ScopeArgs,
        #[arg(long, default_value_t = LIST_LIMIT)]
        limit: usize,
    },
    /// Publish the searchable notes for the current document revision.
    Publish {
        id: String,
        #[arg(long)]
        revision: u64,
        /// Read a JSON array of objects with note, optional kind, and optional work_item fields.
        notes_file: PathBuf,
    },
}

impl DocumentAction {
    pub(super) async fn run(self, access: DocumentAccess, notes_db: PathBuf) -> Result<()> {
        let store = access.store()?;
        match self {
            Self::Create { title, scope, file } => {
                let scope = scope
                    .scope()
                    .context("give --project or --global for the document")?;
                print_json(&store.create(title, scope, read_input(&file)?).await?)
            }
            Self::Update {
                id,
                revision,
                title,
                file,
            } => print_json(
                &store
                    .update(&id, revision, title, read_input(&file)?)
                    .await?,
            ),
            Self::Read { id, revision } => print_json(&store.read(&id, revision).await?),
            Self::Delete { id } => {
                print_json(&store.delete(&id, &LanceStore::new(notes_db)).await?)
            }
            Self::List { scope, limit } => {
                print_json(&store.list(scope.scope().as_ref(), limit).await?)
            }
            Self::Publish {
                id,
                revision,
                notes_file,
            } => {
                let notes: Vec<DocumentNote> = serde_json::from_str(&read_input(&notes_file)?)?;
                let (_guard, info) = store.lock_current(&id, revision).await?;
                let notes_store = LanceStore::new(&notes_db);
                let prepared = if notes.is_empty() {
                    Vec::new()
                } else {
                    prepare_notes(
                        &Memory::new(Bge::load()?, LanceStore::new(&notes_db)),
                        &info,
                        notes,
                    )?
                };
                print_json(
                    &notes_store
                        .publish_document(&info.uri, info.revision, prepared)
                        .await?,
                )
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DocumentNote {
    note: String,
    kind: Option<Kind>,
    work_item: Option<String>,
}

pub(super) fn prepare_notes(
    memory: &Memory<impl Embedder, impl NoteStore>,
    info: &DocumentInfo,
    notes: Vec<DocumentNote>,
) -> Result<Vec<NewNote>> {
    notes
        .into_iter()
        .map(|note| {
            ensure!(
                note.work_item
                    .as_ref()
                    .is_none_or(|item| !item.trim().is_empty()),
                "work item cannot be empty"
            );
            memory.prepare_note(
                &note.note,
                NoteMetadata {
                    source: Some(info.uri.clone()),
                    scope: Some(info.scope.clone()),
                    kind: note.kind,
                    work_item: note.work_item,
                    source_revision: Some(info.revision),
                },
            )
        })
        .collect()
}

fn read_input(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut input = String::new();
        std::io::stdin()
            .read_to_string(&mut input)
            .context("read standard input")?;
        return Ok(input);
    }
    std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}
