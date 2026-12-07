# Forgetmenot skills

These skills teach a coding agent when and how to use the Forgetmenot memory tools. Each skill is a folder with a `SKILL.md` file in the [Agent Skills](https://agentskills.io) format.

| Skill | Use it to |
| --- | --- |
| [`forgetmenot-recall`](forgetmenot-recall/SKILL.md) | Search memory before work and before assumptions. |
| [`forgetmenot-remember`](forgetmenot-remember/SKILL.md) | Save lasting facts, decisions, and preferences. |
| [`forgetmenot-forget`](forgetmenot-forget/SKILL.md) | Delete or replace wrong and old notes. |
| [`forgetmenot-handoff`](forgetmenot-handoff/SKILL.md) | Save and read the state of a task between sessions. |

The skills use the `recall`, `remember`, `list`, and `forget` tools of the `fmn mcp` server. If the agent has no MCP connection, the skills tell it to run the `fmn` command instead. See the [MCP section](../README.md#mcp) of the main README to connect the server.

## Install

Copy or link the folders into the skills directory that your agent reads.

| Scope | Claude Code |
| --- | --- |
| One project | `.claude/skills/` in the project |
| All projects | `~/.claude/skills/` |

```sh
# one project
mkdir -p .claude/skills
cp -R /path/to/forgetmenot/skills/forgetmenot-* .claude/skills/

# all projects (a link keeps the skills up to date)
mkdir -p ~/.claude/skills
for s in /path/to/forgetmenot/skills/forgetmenot-*; do ln -s "$s" ~/.claude/skills/; done
```

Other agents that support Agent Skills read the same folders from their own skills directory. For an agent with no skill support, copy the body of each `SKILL.md` into its instruction file, such as `AGENTS.md`.

## Keep it automatic

A skill loads when the agent decides that its description matches the task. To make recall and save automatic, add a short rule to the project instructions:

```markdown
## Memory

Use the forgetmenot-recall skill at the start of each task. Use the forgetmenot-remember skill when the user states a preference or you make a lasting decision.
```
