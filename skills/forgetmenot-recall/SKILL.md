---
name: forgetmenot-recall
description: Search saved Forgetmenot memory for facts, decisions, and user preferences before you start work or make an assumption. Use at the start of a task, when you resume earlier work, or when the user refers to something from the past.
---

# Recall from memory

Forgetmenot saves short notes and finds them by meaning. Use `recall` to read what earlier sessions saved.

## When to recall

- At the start of a task, before you plan or write code.
- When the user says "as before", "like last time", or "remember when".
- Before you choose a convention, tool, or design that the user could already have decided.
- When you are about to ask the user a question. A saved note can already answer it.

## How to recall

1. Use the `recall` tool of the `forgetmenot` MCP server. If the tools are not available, run `fmn recall "<query>"`.
2. When the project is known, pass its ID in `scope: {"type":"project","id":"<project>"}`. Add `include_global: true` when the user's global notes may apply. The CLI equivalents are `--project <id>` and `--include-global`. Use `kind` or `work_item` when you know the exact type or ticket you need. Write the query as a short natural sentence or question.
3. Run two or three queries from different angles if the first result is weak. Example: the project name, the task topic, and the user's preferences.
4. Add `rerank: true` (or `--rerank`) only when the top results look close in rank and the order matters. It is slower.

## Read the results

Each match has `id`, `text`, `created_at`, `cosine_distance`, and sometimes `source`. A lower `cosine_distance` means a closer match. The tool returns the nearest notes even if they are not related, so check the text.

- Use the distance only to compare matches. There is no fixed limit for a good match, so read the text.
- Check `created_at`. A note can be out of date. If the code or the user disagrees with a note, trust the current code or the user.
- Follow the `source` URI when you need more detail or want to verify the note. Open external files or URLs with the available tools. For an `fmn://document/` URI, pass it as `id` to `document_read`. If recall returns `source_revision`, pass it as `revision` to read the exact version. Otherwise, omit `revision` to open the current version. The CLI equivalent is `fmn document read <uri>` with `--revision <revision>` when available.
- Do not quote a note as fact when you have not checked a claim about code. Verify names, paths, and flags first.
- If a note is wrong or old, follow the `forgetmenot-forget` skill to remove or replace it.

## If nothing matches

If a scope filter returned nothing, try an unscoped query when older notes may lack scope metadata. Check each result for the intended project. If nothing relevant turns up, say so and continue.
