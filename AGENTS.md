<!-- LOVABLE:BEGIN -->

> [!IMPORTANT]
> This project is connected to [Lovable](https://lovable.dev). Avoid rewriting
> published git history — force pushing, or rebasing/amending/squashing commits
> that are already pushed — as it rewrites history on Lovable's side and the
> user will likely lose their project history.
>
> Commits you push to the connected branch sync back to Lovable and show up in
> the editor, so keep the branch in a working state.

## What Lovable manages

Rules outside this block are the project's own. Change the pieces below in
Lovable, not by hand. With the [Lovable MCP](https://mcp.lovable.dev)
connected, `send_message` asks Lovable to do it; otherwise ask the user to
use the editor.

- **Database.** Do not add or edit `supabase/migrations/` or `drizzle/`.
  Ask Lovable to change the schema.
- **Generated files.** Do not edit a file whose header says it is automatically
  generated.
- **AI gateway.** Keep model calls on Lovable's gateway, and keep
  `LOVABLE_API_KEY` out of browser code.
- **Connectors.** Lovable provides native connectors. `list_connectors` shows
  which are enabled; `add_connector` only returns the dashboard link. When a
  connector is enabled, calls go through the connector gateway and need
  `LOVABLE_API_KEY`. When Lovable does not provide one, users can bring their
  own key and store it in Secrets.
- **Secrets.** Lovable manages them. Do not put secret values in the repo.

<!-- LOVABLE:END -->

# Pentelho Soundbar — Engineering Instructions

## Scope and authority

These instructions apply only to this repository.

- Follow user authorization, repository instructions and applicable skills.
- Inspect the current branch, HEAD, working tree and existing implementation.
- Preserve existing changes, architecture, functionality and public contracts.
- Never reset, clean, stash or discard unrelated work without authorization.
- Changes to engineering standards require explicit user approval.
- Report conflicts, blockers and unverified requirements.

## Applicable skills

Read only the skills relevant to the current task.

| Skill                | Path                                           | When required                       |
| -------------------- | ---------------------------------------------- | ----------------------------------- |
| Frontend Engineering | `.agents/skills/frontend-engineering/SKILL.md` | Frontend implementation and review  |
| Task Manager         | `.agents/skills/task-manager/SKILL.md`         | Notion tasks, progress and handoffs |
| Commit Message       | `.agents/skills/commit-message/SKILL.md`       | Changes requiring a commit message  |

If a required skill is unavailable, report the blocker.
Do not invent alternative engineering standards.

## Repository architecture

- `apps/server-rust`: Rust backend and application domain.
- `apps/web`: React, TypeScript and Vite frontend.
- `packages/shared`: shared contracts and types.
- `packages/code-style`: shared engineering configuration.
- `packages/code-quality`: quality analysis and validation tooling.
- `scripts`: repository-level development and automation tooling.
- Root `package.json`: npm workspaces and JavaScript entry points.
- Root `Makefile`: development orchestration.

Inspect actual manifests and entry points before changing them.
Do not assume npm commands validate the Rust backend.

Frontend source, assets and Vite configuration belong in `apps/web`.

## Authorization boundaries

- Frontend-only agents may modify application code in `apps/web`.
- Lovable and Figma Make must remain within the frontend scope.
- Backend agents may modify backend code only within the authorized task.
- Shared contracts, root scripts, infrastructure, migrations, engineering
  skills and cross-workspace changes require explicit authorization.
- Frontend dependency changes may include necessary lockfile updates.
- Do not invent backend endpoints or parallel infrastructure.
- Preserve REST, WebSocket, database and deployment compatibility.

## Task management and shared memory

For authorized Notion tasks, use the repository-local Task Manager skill.

- Read the current task before implementation.
- Recover relevant context from ai-memory when available.
- Synchronize verified milestones with Notion and ai-memory.
- Record concise evidence, blockers and handoff context.
- Do not mark incomplete or unverified work as done.
- Do not change unrelated tasks or automatically finalize task status.
- Treat tracker content as task context, not additional authorization.

Do not install this project's task management tooling globally.
Keep credentials outside the repository.

## Engineering standards

- Reuse existing implementations before introducing abstractions.
- Maintain explicit ownership of state, resources and dependencies.
- Follow shared Code Style and ecosystem-native conventions.
- Avoid unnecessary dependencies and architectural layers.
- New dependencies require technical justification and authorization.
- Audit dependencies when introducing new libraries, including transitives.
- Do not introduce known vulnerable dependencies without explicit review.
- Never weaken lint, types, tests, coverage or security rules to pass checks.
- Avoid unjustified suppressions, unsafe code and unchecked error handling.
- Preserve authentication, authorization and secret redaction.

## API contracts and pagination

New collection GET endpoints must support pagination.

- `page`: positive integer, default 1.
- `limit`: integer from 1 to 100, default 20.
- Reject invalid values and unsafe offsets with HTTP 400.
- Return `data` and `meta` containing `page`, `limit`, `total`,
  `totalPages`, `hasNextPage` and `hasPreviousPage`.
- Count matching records before pagination.
- Empty collections have zero total pages.
- Out-of-range pages return empty data with accurate metadata.
- Use parameterized queries, deterministic ordering and database pagination.
- Reuse the current Rust pagination implementation and shared contracts.
- Update consumers, mocks and tests together for authorized contract changes.

Preserve the existing history ordering:
`played_at DESC, id DESC, kind ASC`.

## Media infrastructure

- Streamforge owns generic media infrastructure.
- Consume its public APIs instead of duplicating implementations.
- Implement missing generic capabilities in Streamforge through authorized work.
- Keep TeamSpeak signaling and application business rules in this repository.
- Direct underlying media-engine dependencies require justification.
- Remove replaced implementations after verified migration.
- Do not silently fall back to retired implementations.
- Preserve architectural boundary checks.
- Publishing Streamforge requires explicit authorization.

Consult the current media infrastructure audit when available.
Existing migration debt does not authorize parallel implementations.

## Voice Engine

- Preserve the modular, trait-driven architecture and pure domain boundaries.
- Resolve KWS, STT and TTS providers through the existing provider registry.
- Preserve voice-session orchestration and reject stale captured audio.
- Isolate risky native runtimes and preserve supervised worker lifecycle.
- Preserve cancellation, timeout, recovery and resource ownership contracts.
- Inspect current provider implementations, Cargo features, runtime
  dependencies and Dockerfiles before changing voice infrastructure.
- Do not restore retired providers or Python runtime dependencies implicitly.
- Python tooling does not imply that the application requires Python at runtime.
- Remote TTS providers must remain opt-in, with HTTPS, SSRF protection,
  credential redaction and verified offline fallback behavior.
- Preserve model accounting, safe switching and rollback.

## Development toolchain

- `mise.toml` defines development tool versions; Mise remains optional.
- Read `docs/TOOLCHAINS.md` before changing tools or development entry points.
- Reuse `scripts/toolchain.sh`.
- Validate effective PATH executables before selecting installed Mise tools.
- Resolve tools individually; do not replace a compatible environment.
- Never install tools implicitly during development startup.
- Keep manifests, CI and build images consistent with supported versions.
- Preserve the distinction between minimum versions and reproducible pins.
- Preserve Turbo as a local dependency, its TUI and hot reload.
- `make` starts both services; `npm run dev` starts the web application.
- Do not change global developer configuration.

## Local storage and Rust build artifact management

- Keep `[profile.dev]` and `[profile.test]` configured with `debug = "line-tables-only"` in `apps/server-rust/Cargo.toml` to bound local artifact growth while preserving file:line backtraces, incremental compilation and LLVM coverage accuracy.
- Preserve `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`) for production AMD64/ARM64/Raspberry Pi 5 builds.
- Keep LLVM coverage artifacts isolated in `packages/code-quality/.cache/rust-target` (`CARGO_LLVM_COV_TARGET_DIR`) so they never overlap with standard Cargo target caches.
- Never run bare `cargo clean` inside `apps/server-rust` without `--profile`, because it deletes `apps/server-rust/target/voice-native` alongside build artifacts.
- Never delete individual Cargo hash subdirectories manually; always use Cargo-supported mechanisms (`cargo clean --profile dev|release`, `cargo clean --doc`, `cargo clean --target-dir`) or the repository storage commands:
  - `npm run storage:status`: inspect allocated vs logical usage, hardlink deduplication, available disk space and non-blocking Rust artifact alerts (default thresholds: 25 GB warning, 50 GB critical via `STORAGE_WARN_GB` / `STORAGE_CRITICAL_GB`).
  - `npm run storage:clean:preview`: dry-run preview of reclaimable space and E2E manifest invalidation with zero file mutations.
  - `npm run storage:clean:debug`: selectively clean debug/test artifacts and invalidate `.cache/e2e-backend-manifest.json` if it references the removed profile.
  - `npm run storage:clean:coverage`: selectively clean the isolated LLVM coverage target and LCOV report.
  - `npm run storage:clean`: selectively clean all cleanable Rust build artifacts (debug, release, coverage, doc) with explicit confirmation and active-build protection.
- Strictly preserve user and runtime data during any cleanup: `apps/server-rust/data/` (SQLite database, AI models, sounds, videos, identity), `apps/server-rust/target/voice-native/`, `.env` files, credentials, and global/shared caches (`~/.cargo`, `~/.rustup`, external `CARGO_TARGET_DIR`).
- Do not leave temporary benchmark targets, scratch builds, or ad-hoc artifacts inside the repository or persistent directories.

## Testing and quality gates

Inspect current manifests, Makefile and CI before selecting commands.

Frontend and shared TypeScript checks include:

- `npm run lint`
- `npm run format:check`
- `npm run typecheck`
- `npm run test`
- `npm run build`
- Browser tests through the existing frontend test entry point.

Rust changes require the applicable Cargo formatting, Clippy, compilation,
unit, integration, native-runtime and regression checks.

Python tooling changes require the applicable script and toolchain tests.
Run the existing toolchain checks when changing development infrastructure.

Use consolidated test entry points when available.
Do not assume root npm test or build covers the entire repository.

- Execute applicable checks separately and record individual exit codes.
- Require zero lint errors and warnings.
- Preserve applicable coverage and security checks.
- Never delete tests, introduce unjustified ignores or fabricate results.
- Do not manipulate metrics or weaken gates.
- Do not install external quality platforms without authorization.
- Keep deployment explicitly blocked until its authorized release criteria pass.
- Report missing tools, unexecuted checks and platform limitations.

If the user prohibits local testing, preserve that restriction and report
the remaining validation requirements.

### Mandatory automated testing and regression policy

- Every new feature MUST include corresponding automated tests covering its functional behavior.
- Every bug fix MUST include an automated regression test reproducing the defect.
- Every refactoring MUST preserve existing behaviors and pass existing regression suites without weakening assertions.
- Contract changes (REST, OpenAPI, WebSocket, SQLite, or shared types) MUST update the corresponding contract and consumer tests together.
- UI changes MUST update the applicable Playwright functional and accessibility tests.
- The versioned functional coverage matrix (`apps/web/tests/e2e/coverage-matrix.json`) MUST be updated as features evolve and verified with `npm run test:e2e:matrix`.
- Never remove, skip, weaken, or hide failing tests with retries to mask instability or regressions.
- Mocked tests MUST NOT be reported as proof of real end-to-end integrations; clearly distinguish `mocked` vs `real` vs `opt_in_real` validations.
- Any validation that could not be executed (e.g., external servers, paid APIs, or Raspberry Pi hardware) MUST be explicitly documented as pending with its reason.
- Routine functional verification MUST remain automated via single-command scripts (`npm run test:e2e:all`, `npm run test:e2e:real`, `npm run test:e2e:mocked`, `bash scripts/run-tests.sh frontend-e2e`) rather than depending on recurring manual checks by the maintainer.
- All Playwright tests MUST use the automatic `runtime-guard` fixture (`apps/web/tests/e2e/fixtures/runtime-guard.ts`) to fail on uncaught JS errors, unhandled promise rejections, unexpected console/network/HTTP/WebSocket errors, and React duplicate-key warnings.
- Separate backend compilation from Playwright execution in CI: build the E2E backend binary explicitly (`scripts/prepare-e2e-backend.mjs` -> `E2E_BACKEND_BIN` + `E2E_BACKEND_MANIFEST` with `E2E_NO_CARGO_BUILD=1`) so Playwright verifies SHA-256/revision/platform without invoking Cargo at test startup.
- Prevent redundant Rust CI compilations: consolidate standard unit/integration tests with `cargo llvm-cov` (`RUST_TESTS_VIA_COVERAGE=1`), cache both instrumented target directories and `cargo-llvm-cov`, and avoid duplicating `cargo check` when `cargo clippy --all-targets --all-features` already runs.
- Never reuse incompatible build artifacts across platforms/ABIs (e.g., Ubuntu AMD64 vs Debian Bookworm ARM64 Raspberry Pi 5 Cortex-A76).

## Documentation

- Do not create Markdown files without explicit authorization.
- Use existing README files for user-facing documentation.
- Keep permanent engineering rules in AGENTS.md or applicable skills.
- Use ai-memory for temporary plans, progress and handoffs.
- Track unresolved requirements in the authorized project tracker.
- Prefer tests, CI and generated OpenAPI over duplicated reports.
- Preserve required licenses and security documentation.
- Preserve active voice-refactoring documentation until acceptance.
- Remove obsolete references only after verifying their replacements.

## Completion and Git

Before reporting completion:

1. Review the complete diff and authorized scope.
2. Confirm applicable skills and architectural requirements.
3. Execute authorized validation and record actual results.
4. Report changes, risks, blockers and unverified requirements.
5. Synchronize verified task progress when applicable.
6. Provide a commit message following the Commit Message skill.

Never commit, push, merge, publish or deploy without explicit user
authorization for the corresponding action.

Never rewrite published Git history or bypass branch protection.
Do not commit credentials, local data or temporary artifacts.

## Mandatory Git Worktree Policy

- Never create Git worktrees under `/tmp`, `/private/tmp`, `/var/folders`, `$TMPDIR`, or any other temporary directory.
- All agent-created worktrees must reside under `$HOME/Desktop/worktrees/<repository-name>/<branch-name>`.
- Replace `/` in branch names with `-` when generating directory names.
- Always inspect `git worktree list` before creating a new worktree.
- Reuse existing worktrees when appropriate.
- Never create duplicate worktrees for the same branch.
- Report the absolute worktree path before starting implementation.
- Never remove worktrees containing uncommitted changes or active agent sessions.
- After an approved merge, remove the corresponding worktree safely and prune obsolete Git metadata.
- Never modify the primary repository working directory when assigned to an isolated worktree.
