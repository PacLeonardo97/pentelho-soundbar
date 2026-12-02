---
name: commit-message
description: Mandatory rule for all AI agents modifying code, configuration, or documentation in this repository to always include a ready-to-use Conventional Commits 1.0.0 commit message at the end of the final response.
---

# Commit Message After Code Changes

## 1. Purpose

Whenever an AI agent creates, modifies, or deletes any file in this repository (code, configuration, infrastructure, tests, or documentation), it MUST end its final response with a ready-to-use commit message describing the changes made.

This applies to every agent working on the project (Antigravity, Codex, Claude Code, Cursor, Lovable, etc.).

## 2. When to apply

- **Always apply** at the end of any turn where at least one repository file was created, edited, moved, or deleted.
- **Skip** on pure Q&A, read-only exploration, or turns where no files were changed.
- Do **not** run `git commit` or `git push` unless explicitly authorized by the user; provide the commit message for the user to review and commit.

## 3. How to build the commit message

1. Verify the exact scope of changes (e.g., via `git status --short` or the exact files edited in the turn).
2. If the user specifically asks for a commit message for **staged** changes, base it strictly on `git diff --cached --stat`.
3. Follow **Conventional Commits 1.0.0** exclusively in **English**:

```text
<type>(<scope>): <short imperative description>

- <concise bullet describing change 1>
- <concise bullet describing change 2>
```

### Format rules

- **Language:** English only (subject, body, and footers).
- **Subject line:**
  - Format: `<type>(<scope>): <description>` (scope is optional).
  - Maximum 72 characters.
  - Use imperative verbs (`add`, `fix`, `update`, `remove`, `refactor`, `implement`).
  - Do not end with a period.
- **Allowed types:** `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`.
- **Breaking changes:** append `!` after `<type>` or `(<scope>)` and add a `BREAKING CHANGE:` footer.
- **Body:** omit for single-line trivial changes; include concise bullet points when multiple files or behaviors changed.

## 4. Output format

Place the commit message at the end of the final response inside a fenced `text` code block under a clear heading (e.g., `### Mensagem de commit` or `### Commit message`):

````markdown
### Mensagem de commit

```text
fix(video): prevent stdout pipe deadlock during torrent streaming
```
````
