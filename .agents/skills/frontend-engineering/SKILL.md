---
name: frontend-engineering
description: Mandatory React, TypeScript and Vite standards for frontend architecture, state ownership, forms, API integration, WebSocket, rendering performance, design system and regression prevention.
---

# Frontend Engineering

Apply to frontend implementation, refactoring and review.
Follow repository authorization boundaries in AGENTS.md.

## Stack and architecture

- Use React, TypeScript, Vite, Tailwind CSS, Zustand,
  TanStack Query, TanStack Form and Zod.
- Do not introduce React Hook Form, Redux, alternative CSS frameworks,
  parallel authentication or replacement backend infrastructure.
- Virtualization requires measured need and authorized dependencies.
- Reuse shared ESLint, Prettier and TypeScript configuration.
- Use feature-oriented organization and existing project conventions.
- Pages compose features; components render; hooks encapsulate reactive
  behavior; stores own client state; services handle external communication.
- Use `apps/web/src/pages/<name>/index.tsx` for page components.
- Export page components without a `Page` suffix.
- Avoid monolithic pages, stores, hooks and unnecessary abstractions.

## State ownership

| State                       | Owner                     |
| --------------------------- | ------------------------- |
| Local UI                    | useState                  |
| Complex local transitions   | useReducer                |
| Shared client state         | Zustand                   |
| Remote server state         | TanStack Query            |
| Form state                  | TanStack Form             |
| Navigation                  | Router / URL              |
| Derived state               | Selectors or calculations |
| Non-reactive mutable values | useRef                    |
| Stable dependencies         | React Context             |

Maintain a single source of truth.
Keep state close to its consumers and avoid unnecessary elevation.

## Zustand

- Use granular selectors and domain-scoped stores.
- Preserve unchanged references and avoid redundant updates.
- Use useShallow when appropriate.
- Centralize mutations through actions.
- Isolate high-frequency state.
- Do not subscribe to entire stores unnecessarily.
- Do not duplicate TanStack Query data into Zustand without justification.

## TanStack Query

- Reuse the centralized QueryClient and query-key factories.
- Centralize query and mutation options.
- Use appropriate stale times and structural sharing.
- Preserve cached content during background fetching.
- Cancel obsolete requests and invalidate only affected resources.
- Reconcile optimistic updates with authoritative server state.
- Do not implement parallel remote-state caches.

## TanStack Form

- Use TanStack Form for non-trivial forms and Zod for validation.
- Use field-level subscriptions and form.Field/form.Subscribe.
- Integrate submissions with TanStack Query mutations.
- Preserve dirty, touched and user-entered values.
- Handle backend validation errors.
- Reset only through explicit actions or intentional lifecycle transitions.
- Do not subscribe pages to all form values.
- Do not create one useState per field in complex forms.
- Never reset forms because of unrelated query or WebSocket updates.

## API, pagination and mocks

- Reuse `apps/web/src/lib/api.ts` and existing authentication.
- Reuse contracts from `@soundbot/shared`.
- Do not invent endpoints, duplicate contracts or expose credentials.
- Keep backend business logic outside rendering components.
- Follow the pagination contract in AGENTS.md.
- Include page, limit, filters and sorting in query keys.
- Consume data and meta; preserve filters and pagination.
- Use placeholder data during page transitions when appropriate.
- Invalidate only affected query families.
- Avoid unnecessary refetches of inactive pages.

Reuse `apps/web/src/mocks/mockApi.ts` when applicable.

- Keep mock contracts consistent with the backend.
- Mock fallback must be development-only and explicitly enabled.
- Network failures, HTTP 5xx and invalid responses may trigger
  authorized development fallback.
- HTTP 4xx must never trigger mock fallback.
- Never present mock mutations as successful real operations.
- Never mask production backend failures.

## WebSocket

- Reuse the centralized connection and domain event handlers.
- Update only affected stores or query caches.
- Prevent duplicate listeners and clean up subscriptions.
- Use controlled reconnection and authoritative resynchronization.
- Preserve the last valid state during temporary disconnections.
- Isolate playback progress, volume, timers and streaming events.
- Do not propagate every event through global React Context.
- Do not invalidate the entire query cache.
- Do not create connections per component.

## Rendering and visual stability

- Preserve component identity, stable keys and unchanged references.
- Avoid nested component declarations and unnecessary remounts.
- Avoid redundant effects and duplicated derived state.
- Keep provider values stable.
- Memoize only when justified.
- Keep high-frequency subscriptions in leaf components.
- Avoid global updates on every animation frame.
- Use local interpolation when appropriate.
- Never disable StrictMode to hide defects.
- Never use timestamps, random values or playback state as keys.
- Distinguish React rendering from actual DOM updates.

Distinguish initial loading, background fetching, mutation,
reconnection, empty, error and ready states.

During background updates preserve content, focus, scroll,
selection, forms, modals and layout dimensions.

Do not replace stable content with skeletons.
Reserve asynchronous content dimensions, use tabular numbers
and respect prefers-reduced-motion.

## Design system and styling

- Use Tailwind CSS and the existing visual identity.
- Preserve typography, tokens, spacing, responsiveness and accessibility.
- Keep light and dark themes consistent.
- Keep the existing Tailwind entry stylesheet minimal.
- Do not introduce additional CSS files or alternative styling systems.
- Avoid inline styles when Tailwind can express the behavior.
- Reuse existing shared UI components and variants.
- Do not redesign unrelated interfaces.

Required shared components:

| Purpose                           | Component           |
| --------------------------------- | ------------------- |
| Text, numeric and multiline input | TextField           |
| Selection                         | SelectField         |
| Boolean toggle                    | Switch              |
| Range control                     | Slider              |
| File selection                    | FileInput           |
| Confirmation                      | ConfirmDialog       |
| Semantic status                   | StatusBadge         |
| Activity history status           | ActivityStatusBadge |
| Buttons                           | Button              |
| Counters                          | CountBadge          |

Native input, select, textarea and dialog elements belong inside
their corresponding shared primitives.

Browser confirmation APIs are prohibited.
Use StatusBadge for semantic states, not categories, metadata,
provider names, languages or counters.
Keep domain-specific status mappings outside generic components.

New primitives and architectural exceptions require justification
and approval. Do not bypass architectural ESLint restrictions.

## Validation

Before implementation identify state owners, affected subscribers,
reusable components and regression risks.

After implementation verify applicable scenarios:

- Unnecessary renders and remounts.
- Duplicate requests and listeners.
- WebSocket lifecycle and reconnection.
- Form, focus, scroll and selection preservation.
- Loading transitions and layout stability.
- High-frequency update isolation.
- Responsive behavior and accessibility.

Add regression tests where practical.
Profile high-frequency changes when instrumentation is available.
Do not claim performance improvements without evidence.

Run applicable frontend quality gates defined in AGENTS.md.
Report all unverified requirements.
