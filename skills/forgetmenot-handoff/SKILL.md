---
name: forgetmenot-handoff
description: Save the state of work to Forgetmenot memory at the end of a session, and read it at the start of the next one. Use when the user says they will stop, switch tasks, or continue later, or when you start a session that continues earlier work.
---

# Hand off work between sessions

A handoff lets a new session continue where an old session stopped. Use the `source` field to keep one handoff per task.

## Choose a source

Use a stable name for the task. Example: `handoff:forgetmenot:mcp-skills`. Use the same name at the start and at the end of the task.

## At the end of a session

1. Run `forget` with `source` set to the handoff name. This removes the old handoff.
2. Run `remember` once for each item below that applies. Use the same `source` each time. Write each note so that it stands alone, and start it with the project and task name.
   - **Goal.** What the task is and why it matters.
   - **State.** What is done, what is in progress, and what is not started. Name files and branches.
   - **Next step.** The first action for the next session.
   - **Decisions.** Choices you made and the reasons.
   - **Open questions and traps.** Anything that is blocked, unknown, or easy to get wrong.
3. Do not save facts that the code or `git log` already show. Do not save secrets.
4. Tell the user in one short line that the handoff is saved and what its source name is.

## At the start of a session

1. Run `recall` with a query about the project and the task. Example: "forgetmenot mcp skills handoff next step".
2. Find the notes that have the handoff `source`. Read them in this order: goal, state, next step.
3. Check the state against the repository: `git status`, `git log`, and the named files. The handoff can be out of date.
4. Tell the user what you found and what you will do next. Then continue the work.

## When the task is complete

Run `forget` with the handoff `source`. Save any lasting lesson as a separate note with `forgetmenot-remember`.
