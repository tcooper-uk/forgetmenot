# Scoped memory and sources

A coding agent planning work in Straddle should be able to recall the project's decisions and workflows, find the Markdown or issue behind a result, and pick up the user's global preferences. Straddle may span several repositories. The same project identity should work from any of them.

## Note metadata

| Field | Proposed meaning |
| --- | --- |
| `scope` | Either `global` or `project` with a stable project ID such as `straddle`. The user chooses the ID once and can reuse it from every repository in the project. |
| `kind` | An optional value from the MCP schema. Start with `decision`, `workflow`, `preference`, and `handoff`. |
| `source` | The URI of the document or issue the note came from, when there is one. Several notes can cite the same source. |
| `work_item` | An optional, exact reference for grouping notes about a ticket across multiple sources. Use the actual issue URL, or a canonical identifier supplied by the project's ticket workflow. Use a repository-qualified reference when ticket numbers can repeat across repositories. |

Use a kind when it helps answer a recurring question about the project or the user.

| Kind | When to use it | Typical lookup |
| --- | --- | --- |
| `decision` | A choice already made, including the rationale when useful. | What did we decide? |
| `workflow` | A repeatable procedure or operating convention. | How do we do this here? |
| `preference` | A user's stated preference at project or global scope. | What does the user prefer? |
| `handoff` | Task state saved specifically for a later session to resume. | Where did we leave off? |

A plan and a spike are often source documents. The notes taken from either can record a decision, a procedure, or a plain finding. A gotcha is usually a fact or constraint, such as “packaging fails if the archive is unsigned.” Save the fact in those words so it is searchable by meaning, and leave `kind` empty. A generic `note` kind would add an equivalent value for the same case. Add a kind later if users repeatedly need it as a filter and agents can apply it consistently.

### Straddle examples

The source URIs below are illustrative. The old string alone is insufficient to recover the original document.

| Current source | Scope | Kind | Possible source |
| --- | --- | --- | --- |
| `straddle:ticket-016-build` | Straddle | `decision` if the note records a choice, otherwise unset | The URI of the build plan |
| `straddle:handoff:ticket-012-done` | Straddle | `handoff` | The handoff document, when one exists |
| `straddle:workflow:tickets` | Straddle | `workflow` | The ticket workflow guide |
| `straddle:preference:commits` | Straddle or global | `preference` | The commit guide, if the preference comes from one |
| `straddle:decision:ticket-003` | Straddle | `decision` | The plan, decision record, or issue that records the decision |
| `straddle:gotchas:ticket-007` | Straddle | Unset for a fact or constraint | The document that records the gotcha, if one exists |
| `straddle:spike:ticket-007` | Straddle | `decision` for a choice the spike led to, unset for a finding | The spike write-up |

Commit conventions documented for Straddle might be a project `workflow`. A preference the user states for all their projects is a global `preference` and can be saved without a source. A caveat and an experiment result can both carry the same `work_item` for ticket 007 and cite different documents.

## First release

1. Add scoped notes and filters to `remember`, `recall`, and `list` in the CLI and MCP. Start with explicit project IDs in calls. Agents should reuse the ID provided by the user or already documented in the project. Repository discovery can follow once there is a need for it.
2. Support exact scope, kind, and work-item filters. Let the project planning flow request project and global notes together. Apply filters before choosing the nearest candidates and reranking. Search across projects when the agent deliberately makes an unscoped query.
3. Update the MCP descriptions and bundled skills. When saving, use the actual URI if the note comes from a document. For tracked Markdown, prefer a stable repository URL that collaborators can open. Use a `file://` URI for local-only files and the actual issue URL for information drawn from an issue. When recalling, use the returned URI to open the original for detail or verification. The agent opens external sources with its existing tools, so FMN's local search continues to work offline. Use a stable document URL across edits so the notes can be refreshed by source.
4. Keep existing note IDs, source strings, and old CLI and MCP calls usable. Existing rows start without scope or kind metadata. Scoped searches include explicitly scoped records. Unscoped searches can still find legacy rows. Return new metadata only when present. Support deliberate metadata updates on existing notes without re-embedding their text. Let an agent propose a migration from old strings and verify each source before changing it.
5. Allow source-based listing and deletion within an explicit scope. A document can be cited by several projects or by both a project and global notes. The existing unscoped source operations keep their current meaning. The refresh skill should list the scoped set first and explain that refreshing a source can affect several kinds of notes.

In the current architecture, the note metadata and search filters belong in `memory`. LanceDB stores the metadata and applies the filters. The CLI and MCP share the same query semantics.

### Example MCP calls

`remember` can save a decision from a Markdown plan and associate it with an issue.

```json
{
  "note": "For ticket 016, Straddle chose to run packaging checks against the built archive because source-tree checks missed missing release files.",
  "scope": {"type": "project", "id": "straddle"},
  "kind": "decision",
  "source": "https://github.com/example/straddle/blob/main/docs/ticket-016-build.md",
  "work_item": "https://github.com/example/straddle/issues/16"
}
```

`recall` can look up what applies to the current project, including the user's global notes.

```json
{
  "query": "What should I know before preparing a release?",
  "scope": {"type": "project", "id": "straddle"},
  "include_global": true
}
```

### Note retrieval and indexes

The new filters can ship with exact cosine search and the existing `source` B-tree. Apply scope, kind, work item, and embedding-model filters before selecting the top candidates. Store scope as a scalar value so project-plus-global recall can use one set-membership predicate. A scalar index can speed up this filter while retaining exact ranking. [Lance scalar indexes](https://lance.org/guide/scalar_indexing/) · [Lance vector prefiltering](https://lance.org/guide/vector_search/#filter-vector-search)

| Field | Indexing plan |
| --- | --- |
| `scope` | Benchmark this first. It is the expected filter on most project recalls. Try a bitmap for a database with relatively few scopes, or a B-tree if there are many distinct project IDs and each lookup selects a small share of notes. |
| `work_item` | Try a B-tree if exact ticket lookups become slow. A ticket usually matches a small set of notes. |
| `kind` | Start with the filter alone. A bitmap is a candidate if kind filtering remains costly after applying scope. |
| `source` | Reuse the existing B-tree for selective source lookups and refreshes. FMN currently builds or updates it when forgetting by source. |

Measure scoped and unscoped recall on a multi-project database with uneven scope sizes, including a project-plus-global query. Compare the exact baseline with the candidate indexes, inspect the query plans, and check write and index maintenance costs. Add an approximate vector index only if exact search over the matching notes becomes a measured bottleneck, and compare its results against the exact baseline. Recently written notes must be visible regardless of index maintenance. Keep index builds out of the schema upgrade and the per-note write path.

## FMN-owned documents

Use a separate local database for full Markdown documents. Enable the feature by default and create its database only when the first FMN-owned document is saved. A note-only installation needs just the notes database, even with documents enabled. Allow users to disable the document tools or set the documents path independently. Default the documents path to a sibling of the selected notes database. `--db` and `FMN_DB` still select the notes database for recall. Document IDs travel with the document database, so moving it preserves its `fmn://document/<id>` links once FMN is pointed at the new path.

Keeping both stores in one database directory as separate tables would also support lazy initialization and would give users one path to back up. A separate document database supports independent backup, restoration, and placement. Recall already searches the notes database by scope. Markdown is loaded when the agent follows an FMN source URI, so the document store can be disabled or unavailable while note search keeps working. If a user has saved documents and wants to preserve both the Markdown and its searchable notes, back up both databases.

Provide CLI and MCP operations to create, read, update, and list documents. For the first pass, let the agent supply short notes and use those notes for search. Persist the Markdown revision before publishing its notes. Keep previous revisions readable and record the source revision on the notes so the agent can read the exact text behind a result. Publish each replacement set in the notes database as a unit, keeping the previous set searchable until the replacement succeeds. Make a retry for the same revision idempotent and keep the newest published set when requests arrive out of order. This avoids depending on a transaction across both databases. Document-level search and automatic extraction can follow after testing this workflow.

The document store uses B-tree indexes on document ID and a key encoding `(document_id, revision)`. FMN serializes revision writes and checks the current revision to enforce unique revision keys in LanceDB. It refreshes the indexes in batches and keeps recent unindexed revisions readable. Document listing starts with a scope filter. Markdown bodies are read by ID in this release. Indexing their contents belongs to a later document-search feature.

Delete a document and its revisions through `document delete` or `document_delete` after the last linked note is removed. The delete operation checks links across all scopes in the selected notes database while holding the note write lock. The forget skill checks for an orphan after removing a note with an FMN source URI.

## Upgrading an existing installation

1. Use `fmn path` with the same `--db` or `FMN_DB` setting as your MCP server to find the notes database. For a rollback copy, stop the existing FMN processes and back up that directory before running the new binary.
2. Update FMN normally, for example with `brew upgrade forgetmenot`, and restart MCP or open a new session for stdio. Keep the existing database path. The new binary can read notes from the old schema immediately, so you can check the database with `fmn list` before making changes.
3. The first write that uses the new metadata adds nullable fields to the existing LanceDB table. Keep existing IDs, timestamps, text, embeddings, and source strings intact. FMN can add the fields in one schema change, recheck on concurrent upgrades, and retry an interrupted attempt. The upgrade runs in place, reuses the existing embeddings, and needs only the notes database. To roll back after the schema change, point the older binary at the backup, which contains the notes as of the time it was made.
4. Existing notes are unscoped and appear in ordinary recall and listing. Project and global filters return explicitly scoped notes. Reclassify old notes in place by ID when useful. An agent can preview likely project, kind, and work-item values from the old source strings. Verify the actual origin before replacing a source string with a URI, and leave uncertain values as they are. Updating metadata alone reuses the existing embedding.

## Acceptance scenarios

- The Straddle API and web repositories use the same project ID. A planning query can pull from both and include global preferences. A similar note from another project stays out of that scoped query.
- An exact work-item filter finds a caveat and an experiment result for ticket 007 even when both have an empty kind. A `decision` filter selects notes that record choices. Each result points to its own source where available.
- A newly saved note is eligible for scoped recall immediately, including when it has yet to be included in a scalar index. With distinct distances at the cutoff, scalar indexes return the same exact nearest matches as an unindexed query on the same data.
- A document cited in two scopes can be refreshed in one scope. The other scope's notes remain available.
- Create a fixture database with the previous release and start the new CLI and MCP against it. Verify IDs, text, timestamps, vectors, and source strings before and after migration. Unscoped queries still find `straddle:decision:ticket-003`, and verified metadata can be added in place. Two concurrent first writes both succeed without duplicating the schema change.
- Updating, listing, and searching a note-only installation leaves the documents path absent. The first document write creates it. Disabling documents afterward leaves ordinary note recall usable.
- A global workflow stored in FMN can be recalled from a project planning session. The agent can open its Markdown offline, and its URI still works after an edit. Retrying an interrupted refresh yields one searchable revision, and retrying an older revision leaves the newer notes searchable.
