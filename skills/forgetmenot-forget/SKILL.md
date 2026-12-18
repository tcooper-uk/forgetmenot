---
name: forgetmenot-forget
description: Delete or replace notes in Forgetmenot and clean up FMN-owned documents after their last linked note is removed. Use when the user asks you to forget something or to refresh notes from a changed document.
---

# Forget notes

Use `forget` to delete notes. It cannot be undone, so be sure of what you delete.

## Choose the right way

- **By ID** removes one note. Use it for a single wrong or old note. Get the ID from `recall`.
- **By source** removes every note with that source in the selected scope. This includes both published and individual notes when they share an FMN document URI. Use `document_publish` to refresh only the published set.

Give exactly one of `id` or `source`. The tool returns how many notes it removed. After forgetting by source, check for an orphan if you removed notes and the source is an FMN document URI.

## Steps to delete one note

1. Run `recall` to find the note. Read its `text` and `id`, and keep its `source` for the orphan check. To see notes without a search, use `list`. Use `list` with `source` to see the notes of one source. Use `list` with `sources` set to see all sources.
2. Check that the text is the note you mean to remove. Do not delete a note only because it is a close match.
3. Use the `forget` tool of the `forgetmenot` MCP server with `id`. If the tools are not available, run `fmn forget --id <id>`.
4. Check that the count is 1. If it is 0, the ID is wrong or the note is already gone.
5. If the removed note had an `fmn://document/` source, check for an orphan.

## Check for an orphaned document

1. For an `fmn://document/` source, call `list` with the exact URI as `source` and `limit: 1`. Leave out scope, kind, and work item so a note anywhere in the selected notes database can keep the document. In the CLI, use `fmn list --source <fmn-uri> --limit 1`.
2. If the list is empty, call `document_delete` with the URI as `id`, or run `fmn document delete <fmn-uri>`. FMN rechecks for links before removing the Markdown and all revisions. If the list has a note or FMN reports a remaining link, keep the document.
3. When a document database is deliberately shared by several notes databases, check each one for references before deleting the document. A successful deletion returns `1`. A return of `0` means the document was already absent.

## Steps to replace an individual note

1. Save the new note first with `remember`. Use the `forgetmenot-remember` skill.
2. Delete the old note by ID and follow the orphan check above.

Do the save before the delete so that no knowledge is lost if a step fails.

## Steps to refresh notes from a source

1. For an FMN-owned document, use `document_update` to save its next revision, then use `document_publish` with the complete set of short notes for that revision. Publication replaces the previous published set and keeps individual linked notes available. Review individual notes by ID if the source change also affects them.
2. For an external source, use `list` with its URI and the intended scope to review the notes. The set can include multiple kinds.
3. Run `forget` with that source and scope, then save the current facts with the same source and scope. The CLI uses `fmn forget --source <uri> --project <id>` or `--global`.

## When the user asks you to forget

Delete the notes that match the request. If the request is broad, such as "forget everything about X", run `recall`, show the user the matching notes, and ask before you delete them. Report how many notes you removed.
