---
name: task-manager
description: Manage authorized Pentelho Soundbar Notion tasks, synchronize verified checklist progress with ai-memory and preserve agent handoffs. Use only inside this repository.
compatibility: Requires macOS Keychain, Python 3, Git, ai-memory and Notion API access.
---

# Task Manager

This skill is exclusive to Pentelho Soundbar.
Do not install or invoke it globally.

Run commands from the repository root.

## Workflow

1. Read AGENTS.md and applicable skills.
2. List tasks when identity is ambiguous.
3. Read the complete authorized task.
4. Recover relevant ai-memory context.
5. Inspect branch, HEAD and working tree.
6. Execute only the authorized scope.
7. Synchronize each verified milestone.
8. Record blockers and handoff context before stopping.

## Commands

```bash
./.agents/skills/task-manager/scripts/task-sync list
./.agents/skills/task-manager/scripts/task-sync read P0
./.agents/skills/task-manager/scripts/task-sync resume P0
```

Replace P0 with the requested task or exact Notion page UUID.
Priority selectors must resolve to exactly one task.

## Verified progress

Use exact checkbox UUIDs returned by the read command.

```bash
printf '%s\n' \
  'CHECKBOX_UUID|done|Concise verified evidence' \
  | ./.agents/skills/task-manager/scripts/task-sync update P0 antigravity
```

Use the actual agent name: antigravity, codex, claude-code or manual.

Batch verified milestones when practical.
Record commands, exit codes, relevant files and actual outcomes.
Keep evidence sanitized, concise and factual.
Never include secrets, credentials or raw private logs.

Only mark items done after their complete criteria are verified.
Require notion=1 and memory=1 for successful synchronization.

On partial failure retry the identical record with the same agent,
branch, HEAD and evidence. Do not claim success prematurely.
Do not run concurrent agents against the same task.

The first real milestone must validate the complete write flow.

## Handoff and completion

Notion owns checklist completion.
ai-memory stores technical context, decisions, blockers and handoffs.

Use native ai-memory skills for unfinished work and continuation.
Do not repeat completed work without evidence of regression.

```bash
./.agents/skills/task-manager/scripts/task-sync finish P0
```

The finish command checks checklist completion; it does not authorize
Git operations or automatically change the task status.

Do not create temporary tracker tasks or change unrelated tasks.
Follow all authorization boundaries in AGENTS.md.
