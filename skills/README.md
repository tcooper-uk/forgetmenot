# Forgetmenot skills

These skills teach a coding agent when and how to use the Forgetmenot memory tools. Each skill is a folder with a `SKILL.md` file in the [Agent Skills](https://agentskills.io) format.

| Skill | Use it to |
| --- | --- |
| [`forgetmenot-recall`](forgetmenot-recall/SKILL.md) | Search memory before work and before assumptions. |
| [`forgetmenot-remember`](forgetmenot-remember/SKILL.md) | Save lasting facts, decisions, and preferences. |
| [`forgetmenot-forget`](forgetmenot-forget/SKILL.md) | Delete or replace wrong and old notes. |
| [`forgetmenot-handoff`](forgetmenot-handoff/SKILL.md) | Save and read the state of a task between sessions. |

The skills use the note tools of the `fmn mcp` server and the document tools when they are enabled. The CLI provides the same operations for agents without an MCP connection. See the [MCP setup](../README.md#mcp).

To save an FMN-owned document and make it searchable, use `document_create` followed by `document_publish` with one or more notes. To add an independent note that points to an existing document, pass its URI as `source` in `remember`. [Agent examples](forgetmenot-remember/SKILL.md)

## Install

Keep the shared copies in `~/.agents/skills/`. Claude Code reads them through directory symlinks in `~/.claude/skills/`. Run this from the repository root after checking out the version you want to install.

```sh
./skills/update.sh
```

Run the same command after an upgrade to refresh the four Forgetmenot skills and their links. If a matching path under `~/.claude/skills/` is a regular file or directory, move it aside so the script can put the symlink there.

For a project-specific Claude Code setup, link the installed skill directories into that project's `.claude/skills/`.

Other agents that support Agent Skills read the same folders from their own skills directory. For an agent with no skill support, copy the body of each `SKILL.md` into its instruction file, such as `AGENTS.md`.

## Keep it automatic

A skill loads when the agent decides that its description matches the task. To make recall and save automatic, add a short rule to the project instructions:

```markdown
## Memory

Use the forgetmenot-recall skill at the start of each task. Use the forgetmenot-remember skill when the user states a preference or you make a lasting decision.
```
