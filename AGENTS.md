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

# SoundBot — Agent Engineering Harness

## 1. Purpose

This document defines the mandatory project-level instructions for all AI agents working on SoundBot, including Lovable, Figma Make, Codex and other development agents.

These instructions are persistent engineering requirements, not optional recommendations.

All agents must preserve the existing architecture, functionality, contracts, infrastructure and visual identity.

## 2. Mandatory skills

Before planning, implementing, modifying, refactoring or reviewing frontend code, agents MUST read and follow:

| Skill                | Path                                           | Scope                                                                                         |
| -------------------- | ---------------------------------------------- | --------------------------------------------------------------------------------------------- |
| Frontend Engineering | `.agents/skills/frontend-engineering/SKILL.md` | Architecture, state management, forms, rendering, WebSocket, performance and visual stability |
| Commit Message       | `.agents/skills/commit-message/SKILL.md`       | Always provide a Conventional Commits message at the end of any response that modifies files  |

The skill is the canonical source of frontend engineering standards.

Agents must:

- Read the applicable skill before modifying code.
- Inspect existing implementations before introducing new abstractions.
- Apply the skill throughout the implementation.
- Validate compliance before completing the task.
- Report requirements that could not be verified.

Do not duplicate or redefine skill requirements in individual implementations.

Do not modify, weaken, remove or bypass a skill to make an implementation pass.

Changes to engineering standards require explicit user approval.

If a required skill cannot be accessed, report the limitation and do not proceed with architectural changes based on assumptions.

## 3. Project structure

SoundBot is an npm workspaces monorepo.

```text
.
├── AGENTS.md
├── .agents/
│   └── skills/
│       └── frontend-engineering/
│           └── SKILL.md
├── apps/
│   ├── server/
│   └── web/
├── packages/
│   ├── shared/
│   └── code-style/
└── package.json
```

### Workspace responsibilities

- `apps/server`: backend application.
- `apps/web`: React + Vite frontend application.
- `packages/shared`: shared contracts and types.
- `packages/code-style`: shared engineering and code-style configuration.
- Root `package.json`: npm workspaces manifest and workspace scripts.

The root package manifest is required for development and production.

The root `dev` script delegates to `dev:web`.

The frontend Vite configuration uses port `8080` for preview.

Do not create frontend source code, public assets or Vite configuration at the repository root.

## 4. Agent responsibilities and boundaries

### Frontend agents

Lovable, Figma Make and agents assigned to frontend tasks must restrict application code changes to `apps/web`.

They may read backend code and shared contracts to understand existing behavior.

They must not modify:

- `apps/server`.
- Backend business logic.
- Database schemas or migrations.
- Backend REST contracts.
- Backend WebSocket contracts.
- Docker infrastructure.
- Shared packages.
- Root workspace configuration.
- Engineering skills.

Exceptions require explicit user authorization.

Frontend dependency changes must remain scoped to the frontend workspace. Necessary lockfile updates are allowed when they correspond to authorized frontend dependency changes.

### Backend agents

Agents explicitly assigned to backend tasks may modify backend code within the authorized scope.

Do not assume that authorization to modify the frontend grants authorization to modify the backend, or vice versa.

### Cross-workspace changes

Changes involving shared contracts, root configuration, shared Code Style, infrastructure or multiple workspaces require explicit authorization.

If a frontend feature requires an unavailable backend capability, document the required contract and report the dependency.

Do not invent backend endpoints or silently implement alternative infrastructure.

## 5. Frontend engineering standards

All frontend implementations must comply with the Frontend Engineering skill.

### Technology stack

Use the existing project stack:

- React.
- TypeScript.
- Vite.
- Tailwind CSS.
- Zustand.
- TanStack Query.
- TanStack Form.
- Zod.
- TanStack Virtual, when justified.
- Shared ESLint and Prettier configuration.

Do not introduce:

- React Hook Form.
- Redux.
- Alternative state management libraries.
- Alternative form management libraries.
- Supabase or Firebase as replacement backend infrastructure.
- Additional authentication systems.
- Alternative CSS frameworks.

New dependencies outside the established stack require justification and explicit approval.

### State ownership

| State category              | Owner                             |
| --------------------------- | --------------------------------- |
| Local UI state              | `useState`                        |
| Complex local transitions   | `useReducer`                      |
| Shared client state         | Zustand                           |
| Remote server state         | TanStack Query                    |
| Form state                  | TanStack Form                     |
| Navigation state            | Router / URL                      |
| Derived state               | Selectors or derived calculations |
| Non-reactive mutable values | `useRef`                          |
| Stable dependencies         | React Context                     |

Every state must have a clearly defined owner.

Avoid duplicated state and unnecessary state elevation.

Do not migrate local state into global stores without a concrete requirement.

### Performance requirements

- Use granular subscriptions.
- Isolate high-frequency state updates.
- Preserve component identity.
- Preserve unchanged object references.
- Avoid unnecessary remounts.
- Avoid unstable keys.
- Avoid redundant effects.
- Avoid monolithic pages and stores.
- Avoid indiscriminate memoization.
- Do not disable React StrictMode to hide defects.

Playback progress, volume, metrics and WebSocket events must not cause unrelated components to render unnecessarily.

Follow the detailed requirements in the Frontend Engineering skill.

## 6. Frontend organization

Use feature-oriented architecture where appropriate.

Pages should primarily compose components and features.

Keep business logic, state management, API integrations and rendering responsibilities separated.

Page components must follow the existing convention:

```text
apps/web/src/pages/<name>/index.tsx
```

Page components must be exported without a `Page` suffix.

Example:

```tsx
export function Music() {
  return (
    <>
      <MusicSearch />
      <MusicLibrary />
      <MusicQueue />
      <MusicPlayer />
    </>
  );
}
```

Do not centralize all feature state inside page components.

Do not introduce unnecessary directories, abstractions or architectural layers.

Inspect and reuse existing components, hooks, services and utilities before creating new ones.

## 7. Styling and design system

The frontend uses Tailwind CSS exclusively.

The existing `style.css` must contain only the Tailwind CSS import:

```css
@import "tailwindcss";
```

Do not create additional CSS files.

Shared visual components and styling conventions are maintained in:

```text
apps/web/src/components/ui.tsx
```

Reuse existing components, including Button, Panel and shared field classes.

Preserve:

- Visual identity.
- Design tokens.
- Typography.
- Spacing.
- Responsive behavior.
- Light and dark themes.
- Accessibility.
- Component variants.

Do not redesign unrelated interfaces.

Do not introduce inline styles or alternative styling systems when Tailwind utilities can express the same behavior.

## 8. Visual stability

All frontend changes must preserve visual continuity during state updates.

Distinguish between:

- Initial loading.
- Background fetching.
- Mutation.
- Reconnecting.
- Empty.
- Error.
- Ready.

During background updates, preserve:

- Existing content.
- Component identity.
- Scroll position.
- Input focus.
- Form values.
- Modal state.
- Selection.
- Layout dimensions.

Do not replace existing content with skeletons during background fetching.

Do not remount components to update individual properties.

Reserve dimensions for asynchronous content and images.

Use tabular numbers for frequently changing numeric values.

Avoid unnecessary animations and layout shifts.

Respect `prefers-reduced-motion`.

## 9. API integration

Reuse the existing API client:

```text
apps/web/src/lib/api.ts
```

Reuse existing authentication, request handling and error handling mechanisms.

Use shared contracts from `@soundbot/shared` when available.

Do not:

- Create parallel HTTP clients unnecessarily.
- Invent backend endpoints.
- Duplicate existing contracts.
- Expose credentials.
- Silently change request or response formats.
- Implement backend business logic in frontend components.

Use TanStack Query for remote state, caching, queries and mutations.

Centralize query keys and invalidate only affected resources.

## 10. Development mocks

The existing mock implementation is located at:

```text
apps/web/src/mocks/mockApi.ts
```

The existing API client supports mock fallback when `DEBUG=true` is configured in `apps/web/.env` and the backend request fails because of:

- Network errors.
- HTTP 5xx responses.
- Invalid or non-JSON responses.

HTTP 4xx responses must never trigger mock fallback.

Mock fallback exists exclusively to support development without backend access.

Requirements:

- Mock contracts must match real backend contracts.
- Mock pagination must follow the real pagination contract.
- Mock behavior must remain isolated from production.
- Mock responses must not be presented as successful real backend operations.
- Do not silently mask production backend failures.
- Do not automatically replay failed mutations against mocks in a way that implies a real operation succeeded.
- Do not introduce additional mock systems unnecessarily.

When backend contracts change through authorized work, update the corresponding consumers, mocks and tests together.

## 11. WebSocket integration

Reuse the centralized WebSocket connection.

Do not create one connection per component or feature.

Route incoming events to domain-specific handlers.

Update only affected Zustand stores or TanStack Query caches.

Requirements:

- Granular subscriptions.
- Listener cleanup.
- Duplicate listener prevention.
- Controlled reconnection.
- State resynchronization after reconnecting.
- Preservation of the last valid state.
- Isolation of high-frequency events.

Do not propagate every WebSocket event through a global React Context.

Do not invalidate the entire query cache after receiving an event.

Do not refetch unrelated resources.

Progress events must update only the consumers of playback progress.

Queue events must update only affected queue resources and consumers.

## 12. Pagination contract

All new GET endpoints that return collections must use pagination.

When an existing collection endpoint is intentionally migrated, update its consumers, mocks and tests together.

Do not silently change existing API contracts.

Frontend agents must consume the pagination contract without modifying backend implementations.

### Query parameters

| Parameter | Type    | Default | Constraints           |
| --------- | ------- | ------- | --------------------- |
| `page`    | Integer | `1`     | Positive integer      |
| `limit`   | Integer | `20`    | Between `1` and `100` |

Invalid values, fractional values, negative values, arrays and offsets outside the safe integer range must return HTTP `400`.

### Response

HTTP `200`:

```json
{
  "data": [],
  "meta": {
    "page": 1,
    "limit": 20,
    "total": 0,
    "totalPages": 0,
    "hasNextPage": false,
    "hasPreviousPage": false
  }
}
```

### Semantics

- `total` counts all records matching the filters before pagination.
- `totalPages = Math.ceil(total / limit)`.
- `hasNextPage = page < totalPages`.
- `hasPreviousPage = page > 1`.
- A page beyond the last page returns an empty `data` array while preserving the requested page and correct total.
- An empty collection has `totalPages: 0`.

### Backend implementation

For authorized backend tasks, use:

```text
apps/server/src/shared/pagination-handler.ts
```

Reuse:

- `PaginationHandler`.
- `PaginatedResponse<T>`.
- `PaginationMeta`.

Shared pagination types are provided by `@soundbot/shared`.

Repositories must:

- Execute counting and pagination in the database.
- Use parameterized queries.
- Use deterministic ordering.
- Use `LIMIT` and `OFFSET`.
- Avoid loading complete collections into memory.
- Maintain consistency between count and returned records.
- Use transactions when appropriate.

### Frontend implementation

Frontend consumers must:

- Consume `data` and `meta`.
- Include page, limit, filters and sorting in query keys.
- Use TanStack Query for paginated resources.
- Preserve existing data during background fetching.
- Use placeholder data during page transitions when appropriate.
- Avoid unnecessary requests.
- Preserve pagination and filters during unrelated updates.
- Invalidate only affected resource queries.
- Keep mocks consistent with backend pagination.

### Playback history

`GET /api/history` follows this pagination contract.

The backend ordering is:

```sql
played_at DESC, id DESC, kind ASC
```

WebSocket events affecting history must update or invalidate the affected history query family, including relevant cached pages.

Do not invalidate unrelated query families.

Avoid triggering immediate refetches for inactive pages unnecessarily.

## 13. Code Style

All code must comply with the shared Code Style workspace:

```text
packages/code-style/
```

Reuse the existing ESLint, Prettier and TypeScript configurations.

Do not:

- Create conflicting local configurations.
- Reduce rule severity to make lint pass.
- Disable rules globally to hide defects.
- Introduce unnecessary `eslint-disable` directives.
- Introduce unnecessary `@ts-ignore` or `@ts-nocheck` directives.
- Bypass type checking.
- Introduce explicit `any` merely to avoid proper typing.

Exceptions require a concrete technical justification.

Security-related exceptions require explicit review and local documentation.

Changes to shared Code Style require explicit user authorization.

## 14. Testing and regression prevention

Every implementation must preserve existing functionality.

Create or update tests when applicable.

Performance-related changes must include regression coverage where practical.

Validate:

- Component identity.
- Granular subscriptions.
- Unnecessary remounts.
- Duplicate requests.
- Duplicate WebSocket listeners.
- Form stability.
- Focus preservation.
- Scroll preservation.
- Loading transitions.
- Layout stability.
- Playback state isolation.

Reuse the existing test infrastructure.

Do not delete or weaken existing tests to make an implementation pass.

Do not fabricate test results.

## 15. Mandatory quality gates

After any code or configuration change, execute the applicable project scripts from the repository root.

Required checks:

```bash
npm run lint
npm run format:check
npm run typecheck
npm run test
npm run build
```

Use the actual script names defined in the repository.

Do not create or modify root scripts without authorization.

Lint must complete without errors or warnings.

Relevant tests must pass, including newly created regression tests.

Type checking and build must pass.

For changes involving high-frequency frontend updates, use React Profiler or equivalent instrumentation when available.

If a required check cannot be executed because of environment limitations, missing scripts or unavailable dependencies:

- Report the exact limitation.
- Report which checks were executed.
- Report which checks remain unverified.
- Do not claim that unexecuted checks passed.
- Do not bypass commit and push requirements.

## 16. Definition of Done

An implementation is complete only when:

- The requested functionality is implemented.
- Applicable engineering skills have been followed.
- Changes remain within the authorized scope.
- Existing functionality is preserved.
- Existing API contracts are respected.
- State ownership is explicit.
- Subscriptions are granular.
- No unnecessary state duplication is introduced.
- No unnecessary remounts are introduced.
- Visual stability is preserved.
- Accessibility is preserved.
- Relevant tests pass.
- Required quality gates pass.

Any unverified requirement must be explicitly reported.

Do not weaken engineering standards to deliver a feature faster.

## 17. Commit and push

Only commit and push after:

- Creating or updating tests when applicable.
- Confirming that all relevant tests pass.
- Confirming that `npm run typecheck` passes.
- Confirming that `npm run lint` completes without errors or warnings.
- Confirming that the remaining applicable quality gates pass.

Commit and push only when authorized by the user or the active development workflow.

All commit messages must be written exclusively in English.

Follow Conventional Commits 1.0.0.

Required format:

```text
<type>(<scope>): <description>
```

The scope is optional.

Requirements:

- Use a short, objective and specific description.
- Prefer a maximum of 72 characters.
- Use imperative verbs such as `add`, `update`, `fix`, `remove`, `implement` and `refactor`.
- Do not end the description with a period.
- Use the commit body to explain complex changes when necessary.
- Write commit bodies and footers exclusively in English.
- Keep each commit logical, cohesive and independent whenever possible.
- Do not include temporary files, credentials, secrets, local data or unnecessary artifacts.

### Commit types

| Type       | Purpose                                       |
| ---------- | --------------------------------------------- |
| `feat`     | New functionality                             |
| `fix`      | Bug fixes                                     |
| `docs`     | Documentation changes                         |
| `style`    | Formatting without behavioral changes         |
| `refactor` | Code restructuring without functional changes |
| `perf`     | Performance improvements                      |
| `test`     | Test creation or updates                      |
| `build`    | Build or dependency changes                   |
| `ci`       | Continuous integration and delivery changes   |
| `chore`    | General maintenance                           |
| `revert`   | Reverting previous changes                    |

For breaking changes, use `!` after the type or scope and document the change in a `BREAKING CHANGE:` footer.

Do not rewrite published Git history.

Do not force push, rebase, amend or squash commits that have already been pushed to the Lovable-connected branch.

### Valid examples

```text
feat(soundbar): add YouTube Music playback
feat(video): implement local video streaming
feat(teamspeak): add YouTube video broadcasting
fix(player): handle playback interruption
fix(frontend): prevent unnecessary component remounts
refactor(backend): improve media processing
refactor(frontend): isolate player state subscriptions
refactor(forms): migrate forms to TanStack Form
perf(websocket): isolate high-frequency playback events
perf(frontend): eliminate loading flicker
test(soundbar): add playback integration tests
test(frontend): verify form state preservation
docs(harness): add frontend engineering standards
docs: update project documentation
chore(deps): update project dependencies
```

## 18. Agent execution workflow

Before implementation:

1. Read this document.
2. Read all applicable skills.
3. Identify the authorized scope.
4. Inspect existing implementations.
5. Identify reusable components and services.
6. Identify affected contracts and state owners.
7. Identify potential regressions.

During implementation:

1. Make incremental changes.
2. Preserve existing architecture.
3. Follow the applicable skills.
4. Avoid unrelated changes.
5. Maintain a working application.
6. Add or update relevant tests.

After implementation:

1. Review the changes.
2. Verify architectural compliance.
3. Execute mandatory quality gates.
4. Verify relevant regression scenarios.
5. Report implemented changes.
6. Report validation results.
7. Report limitations and unverified requirements.
8. Commit and push only when authorized and all requirements are satisfied.

## 19. Harness governance

The project engineering harness consists of:

- `AGENTS.md`.
- Versioned skills under `.agents/skills/`.
- Shared Code Style configuration.
- TypeScript configuration.
- Automated tests.
- Build validation.
- CI quality gates, when configured.

The same engineering standards apply to Lovable, Figma Make, Codex and any other development agent.

Tool-specific project instructions must remain consistent with the canonical skills.

Do not introduce conflicting architectural standards between development tools.

Do not modify the harness without explicit user approval.

When an implementation conflicts with the harness, correct the implementation rather than weakening the harness.

## Media Infrastructure Ownership

- Streamforge is the single source of truth for generic media infrastructure.
- The application must consume public Streamforge APIs instead of duplicating their implementation.
- Generic media capabilities missing from Streamforge must be implemented in Streamforge rather than permanently duplicated in the application.
- TeamSpeak-specific signaling and business rules must remain in the application.
- Direct dependencies on underlying media engines require explicit architectural justification.
- Legacy implementations must be removed after successful migration.
- Silent fallbacks to replaced implementations are prohibited.
- Media infrastructure changes must preserve existing behavior and security guarantees.
- Architectural boundary checks must pass in CI.
- Publishing a new Streamforge version requires explicit user authorization.

Migration status and temporary capability gaps are tracked in
`apps/server-rust/docs/MEDIA_INFRASTRUCTURE_AUDIT.md` (relative to the repository root).
Existing gaps are migration debt, not authorization to add parallel implementations.

## Development toolchain policy

- `mise.toml` is the central source of development tool versions; Mise is optional.
- Read `docs/TOOLCHAINS.md` before changing tool versions or development entry points.
- Reuse `scripts/toolchain.sh`: validate the effective PATH executable version first,
  then select an already installed Mise tool when necessary. Resolve tools individually;
  do not replace compatible native tools by loading an entire Mise environment.
- Never implicitly install tools during development startup. Installation requires an
  explicit setup/install command. Do not change developer global configuration.
- Keep ecosystem declarations, build images and CI consistent with Mise. Preserve the
  distinction between supported minimums and reproducible pins. Run
  `npm run check:toolchains` and `npm run test:toolchains` after changes.
- Turbo stays a local npm dependency. Preserve its TUI, hot reload and development
  environment propagation. `make` starts both services; `npm run dev` starts the web app.
- Keep OS media libraries and application dependencies in their existing ownership.
  Do not update dependencies as a side effect of toolchain maintenance.

## Documentation policy

- Do not create Markdown files without explicit user authorization.
- Keep user-facing instructions in existing README files and permanent engineering rules in AGENTS.md or existing skills.
- Use ai-memory for temporary plans, handoffs and progress when available; report unavailable access rather than inventing records.
- Track unresolved work in GitHub Issues or the existing authorized active tracker; do not discard unresolved requirements.
- Prefer automated tests, CI and generated OpenAPI over duplicated reports. Preserve required license notices and security documentation.
- Update existing documentation and remove obsolete references; do not recreate retired historical reports.
- Preserve REFACTOR_TTS_VOICE.md and docs/refactoring/VOICE_ENGINE_REFACTORING.md until the active voice refactor is accepted.
-

## Voice Engine Architecture

- The Voice Engine follows a modular, trait-driven architecture under `apps/server-rust/src/domain/voice/engine/` with zero direct infrastructure imports in the pure domain layer (enforced by `stage1_domain_engine_has_zero_direct_infrastructure_dependencies`).
- All live KWS, STT, and TTS providers must be resolved through `VoiceProviderRegistry` rather than instantiating concrete engines in handlers or listeners.
- Active voice interactions must be driven by `VoiceSessionOrchestrator` (`Idle -> Acknowledging -> ListeningCommand -> Transcribing -> Executing -> Cooldown -> Idle`), rejecting stale audio captured before the listening window opens.
- Risky native FFI engines (`whisper-rs` / `whisper.cpp`) run inside an isolated persistent subprocess (`soundbot-server --whisper-worker`) supervised by `SupervisedIpcWorker` with POSIX signal classification, backoff, and circuit breaking so native faults never terminate the backend.
- The native voice recognition runtime (Earshot/Energy VAD, pure-Rust `native_kws` MFCC+DTW, isolated Whisper) and `espeak-ng` must remain free of Python dependencies (`vosk` is removed from Docker). `python3` in Docker is preserved for `yt-dlp` and `/opt/piper-venv` (`piper-tts` / `OHF-Voice/piper1-gpl`) so modern PiperHub multi-codepoint voices (`cadu`, `razo`) work without regression.
- Commercial/remote TTS providers are strictly opt-in, disabled by default, enforce HTTPS + SSRF validation, redact API keys in logs/responses/process args, and fall back to local offline TTS on failure.
- Model storage accounting and safe model switching with automatic rollback are managed through `ModelManager` (`GET /api/voice-triggers/engine/models/summary`, `POST /api/voice-triggers/engine/models/switch`).

### Mandatory shared UI components

All frontend implementations must reuse the existing
shared UI components.

| Purpose                          | Required component  |
| -------------------------------- | ------------------- |
| Text and numeric inputs          | TextField           |
| Multiline text inputs            | TextField           |
| Selection controls               | SelectField         |
| Boolean toggles                  | Switch              |
| Range controls                   | Slider              |
| File selection and drag-and-drop | FileInput           |
| Confirmation dialogs             | ConfirmDialog       |
| Semantic status indicators       | StatusBadge         |
| Activity history status          | ActivityStatusBadge |
| Buttons                          | Button              |
| Counters                         | CountBadge          |

Native input, select, textarea and dialog elements
must only be implemented inside their corresponding
shared UI components.

Browser confirmation APIs are prohibited.

StatusBadge must be used for semantic status indicators,
including operational, loading, availability, playback,
download and error states.

Do not use StatusBadge for categories, metadata,
provider names, languages or counters.

Keep domain-specific status mappings outside the
generic StatusBadge component.

Do not duplicate existing component styling.

Do not bypass architectural ESLint restrictions through
inline disable directives, aliases or alternative APIs.

Any new shared UI primitive or architectural exception
requires explicit technical justification and approval.
