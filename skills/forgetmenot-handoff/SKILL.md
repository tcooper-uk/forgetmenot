---
name: forgetmenot-handoff
description: Save the state of work to Forgetmenot memory at the end of a session, and read it at the start of the next one. Use when the user says they will stop, switch tasks, or continue later, or when you start a session that continues earlier work.
---

# Hand off work between sessions

A handoff lets a new session continue where an old session stopped. Use the project scope and `kind: "handoff"`. Use the task's canonical `work_item` if it has one.

## Choose a source

If the project keeps handoffs in Markdown, use the URI of its handoff file. When FMN owns the Markdown, reuse the document ID or `fmn://document/` URI for the task. Use the project scope and work item to find a handoff without a document.

## At the end of a session

1. Find the existing handoff with the project scope, `kind: "handoff"`, and the task's work item when available.
2. For an FMN-owned handoff, save the Markdown with `document_create` or `document_update`, then publish the complete set of short notes with `document_publish`. For a handoff without an FMN-owned document, save each note with `remember` and replace old notes by ID. Write each note so that it stands alone, and start it with the project and task name.
   - **Goal.** What the task is and why it matters.
   - **State.** What is done, what is in progress, and what is not started. Name files and branches.
   - **Next step.** The first action for the next session.
   - **Decisions.** Choices you made and the reasons.
   - **Open questions and traps.** Anything that is blocked, unknown, or easy to get wrong.
3. Do not save facts that the code or `git log` already show. Do not save secrets.
4. Tell the user where the handoff is saved.

## At the start of a session

1. Use `list` with the project, handoff kind, and work item, or `recall` with a query about the project and task.
2. Follow the source URI if present and read the goal, state, and next step. Check older unscoped notes for the task if the scoped lookup comes up empty.
3. Check the state against the repository: `git status`, `git log`, and the named files. The handoff can be out of date.
4. Tell the user what you found and what you will do next. Then continue the work.

## When the task is complete

Use `forgetmenot-forget` to remove the handoff notes by ID, including its orphan check for an FMN-owned handoff document. Save any lasting lesson as a separate note with `forgetmenot-remember`.
