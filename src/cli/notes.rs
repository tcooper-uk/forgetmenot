use anyhow::{Result, ensure};
use clap::Args;

use crate::memory::{Kind, NoteEdit, NoteFilter, NoteMetadata, Scope};

#[derive(Args)]
pub(super) struct ScopeArgs {
    /// Use the scope of this project.
    #[arg(long, value_parser = project_id, conflicts_with = "global_scope")]
    project: Option<String>,
    /// Use the user's global scope.
    #[arg(long = "global")]
    global_scope: bool,
}

impl ScopeArgs {
    pub(super) fn scope(self) -> Option<Scope> {
        self.project
            .map(|id| Scope::Project { id })
            .or(self.global_scope.then_some(Scope::Global))
    }
}

#[derive(Args)]
pub(super) struct FilterArgs {
    #[command(flatten)]
    scope: ScopeArgs,
    /// Include global notes alongside the project notes.
    #[arg(long, requires = "project")]
    include_global: bool,
    /// Filter to decision, workflow, preference, or handoff.
    #[arg(long)]
    kind: Option<Kind>,
    /// Filter to the exact work item identifier.
    #[arg(long, value_parser = work_item_id)]
    work_item: Option<String>,
}

impl FilterArgs {
    pub(super) fn filter(self, source: Option<String>) -> NoteFilter {
        NoteFilter {
            scope: self.scope.scope(),
            include_global: self.include_global,
            kind: self.kind,
            work_item: self.work_item,
            source,
        }
    }
}

#[derive(Args)]
pub(super) struct NoteFields {
    /// Identifier for the text this note came from. Prefer a stable URI.
    #[arg(long, value_parser = non_blank)]
    source: Option<String>,
    #[command(flatten)]
    scope: ScopeArgs,
    /// Use decision, workflow, preference, or handoff.
    #[arg(long)]
    kind: Option<Kind>,
    /// The exact work item identifier.
    #[arg(long, value_parser = work_item_id)]
    work_item: Option<String>,
}

impl NoteFields {
    pub(super) fn metadata(self) -> NoteMetadata {
        NoteMetadata {
            source: self.source,
            scope: self.scope.scope(),
            kind: self.kind,
            work_item: self.work_item,
            source_revision: None,
        }
    }

    pub(super) fn edit(self, clear: &[MetadataField]) -> Result<NoteEdit> {
        let metadata = self.metadata();
        Ok(NoteEdit {
            source: field_edit(metadata.source, clear, MetadataField::Source)?,
            scope: field_edit(metadata.scope, clear, MetadataField::Scope)?,
            kind: field_edit(metadata.kind, clear, MetadataField::Kind)?,
            work_item: field_edit(metadata.work_item, clear, MetadataField::WorkItem)?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum MetadataField {
    Source,
    Scope,
    Kind,
    WorkItem,
}

fn field_edit<T>(
    value: Option<T>,
    clear: &[MetadataField],
    field: MetadataField,
) -> Result<Option<Option<T>>> {
    if clear.contains(&field) {
        ensure!(value.is_none(), "cannot set and clear the same field");
        return Ok(Some(None));
    }
    Ok(value.map(Some))
}

pub(super) fn non_blank(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("source cannot be empty".into());
    }
    Ok(value.to_owned())
}

fn project_id(value: &str) -> Result<String, String> {
    non_blank(value).map_err(|_| "project ID cannot be empty".into())
}

fn work_item_id(value: &str) -> Result<String, String> {
    non_blank(value).map_err(|_| "work item cannot be empty".into())
}
