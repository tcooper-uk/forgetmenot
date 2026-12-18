---
name: forgetmenot-remember
description: Save a durable fact, decision, or user preference to Forgetmenot memory. Use when saving a note, linking a note to a document, or making an FMN-owned Markdown document searchable.
---

# Save notes and documents

| What the user wants | What the agent calls |
| --- | --- |
| Save a new document and make it findable through one or more notes | `document_create`, then `document_publish` with a `notes` array. One note is enough. |
| Add one independent note about an existing document | `remember` with the document URI in `source`. |

A document can have both published notes and individual notes. Publishing a new revision replaces the published set and keeps the individual notes.

## Save a document with searchable notes

Call `document_create` with the full Markdown and its scope.

```json
{
  "title": "Release workflow",
  "scope": {"type": "project", "id": "straddle"},
  "markdown": "# Release workflow\nRun packaging checks against the built release archive."
}
```

Take the returned document ID and revision and pass them to `document_publish` as `id` and `revision`. Put the short notes you want recall to find in `notes`. The example publishes a single note from revision 1.

```json
{
  "id": "<document-id>",
  "revision": 1,
  "notes": [
    {
      "note": "Straddle runs packaging checks against the built release archive.",
      "kind": "workflow"
    }
  ]
}
```

Add an object to `notes` for each other fact the document should surface in recall. Each item takes `note` and can include `kind` and `work_item`. FMN supplies the document's scope, URI, and revision. On recall, use the returned `source_revision` to read the exact Markdown behind the note.

When the full Markdown changes, call `document_update` with the current revision. Publish the complete set of short notes using the new revision it returns. Repeating a successful publish for the same revision keeps its existing published set.

## Save an individual note

Use `remember` for a standalone fact or observation. When a document or issue is its source, pass the actual URI as `source`. For tracked Markdown, prefer a stable repository URL. For a local-only file, use a `file://` URI. For a note about an existing FMN-owned document, pass its `fmn://document/<id>` URI. Opening that link reads the current revision.

Here are `remember` arguments for an additional note linked to the same release document.

```json
{
  "note": "Straddle tracks release sign-off in ticket 016.",
  "scope": {"type": "project", "id": "straddle"},
  "kind": "decision",
  "source": "fmn://document/<document-id>"
}
```

Run `recall` first to check for the same fact. Use the project's existing ID for project scope and use `{"type":"global"}` for notes that apply across the user's projects. Choose `decision`, `workflow`, `preference`, or `handoff` when useful. A general fact can leave `kind` empty. Use `work_item` for an exact issue URL or the project's canonical ticket ID.

For the CLI, use `fmn remember` with `--source <uri>` and `--project <id>` or `--global`. Keep the returned note ID for edits or deletion, and tell the user what you saved.

## What to save as an individual note

Save facts that stay true and that a future session cannot get from the code or from `git log`.

- User preferences and working style.
- Decisions and the reason for them.
- Constraints from outside the repository, such as deadlines, other teams, or hosted systems.
- Surprises that took effort to find, such as a trap, a failed approach, or its cause.

Save only what you have checked or what the user said. Use the `forgetmenot-handoff` skill for progress and next steps. Keep secrets, passwords, and private personal data out of memory.

## How to write a note

1. Write one fact per note. Search works best on one idea.
2. Make the note stand alone. Name the project, the tool, and the subject.
3. State the reason with the fact. A fact with no reason is hard to apply later.
4. Use plain, complete sentences. Keep the note under about 100 words. The hard limit is 512 tokens.
5. Use absolute dates, such as `2026-12-06`.
