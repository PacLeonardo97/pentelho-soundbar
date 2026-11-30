***

name: frontend-engineering
description: Mandatory engineering standards for React and Vite frontend architecture, state management, forms, rendering performance, WebSocket subscriptions, visual stability and regression prevention. Apply whenever creating, modifying, refactoring or reviewing frontend code.
---

# Frontend Engineering Harness

## 1. Scope

These rules are mandatory for all frontend changes, regardless of the AI agent, development tool or implementation environment.

Apply this skill before modifying:

- Pages.
- Components.
- Layouts.
- Hooks.
- Stores.
- Forms.
- API integrations.
- WebSocket integrations.
- Providers.
- Navigation.
- Design system components.

Preserve existing architecture, functionality, contracts and visual identity.

## 2. Technology standards

Use:

- React.
- TypeScript.
- Vite.
- Zustand.
- TanStack Query.
- TanStack Form.
- Zod.
- TanStack Virtual when justified.
- Shared ESLint and Prettier configuration.

Do not introduce React Hook Form, Redux or alternative state management libraries without explicit approval.

## 3. State ownership

Every state must have a clearly defined owner.

| State category              | Owner                             |
| --------------------------- | --------------------------------- |
| Local UI state              | useState                          |
| Complex local transitions   | useReducer                        |
| Shared client state         | Zustand                           |
| Remote server state         | TanStack Query                    |
| Form state                  | TanStack Form                     |
| Navigation state            | Router / URL                      |
| Derived state               | Selectors or derived calculations |
| Non-reactive mutable values | useRef                            |
| Stable dependencies         | React Context                     |

Never duplicate state unnecessarily.

Maintain a single source of truth.

Keep state as close as possible to its consumers.

Do not elevate state without a concrete requirement.

## 4. Architecture

Use feature-oriented architecture.

Pages compose features.

Components render interfaces.

Hooks encapsulate reusable reactive behavior.

Stores manage shared client state.

Services handle external communication.

Schemas validate data.

Do not place unrelated responsibilities in the same component.

Do not create monolithic pages, hooks or stores.

Avoid unnecessary abstractions.

## 5. Zustand rules

- Use granular selectors.
- Subscribe only to required properties.
- Preserve unchanged references.
- Avoid redundant updates.
- Use useShallow when appropriate.
- Separate high-frequency state.
- Keep stores scoped by domain.
- Centralize state mutations through actions.

Never subscribe to an entire store unnecessarily.

Never duplicate TanStack Query data into Zustand without justification.

## 6. TanStack Query rules

- Reuse a centralized QueryClient.
- Use query key factories.
- Centralize query and mutation options.
- Use appropriate stale times.
- Preserve cached data during background fetching.
- Invalidate only affected resources.
- Use structural sharing.
- Cancel obsolete requests.
- Use optimistic updates when appropriate.
- Reconcile optimistic updates with authoritative server state.

Never implement redundant query caches.

Never replace an entire page with loading UI during background refetch.

## 7. TanStack Form rules

- Use TanStack Form for non-trivial forms.
- Use Zod schemas.
- Use field-level subscriptions.
- Subscribe only to required form state.
- Use form.Field and form.Subscribe appropriately.
- Integrate submissions with TanStack Query mutations.
- Preserve dirty and touched state.
- Preserve user input during external updates.
- Handle backend validation errors.
- Reset forms only through explicit user actions or intentional lifecycle transitions.

Never subscribe an entire page to all form values.

Never create one useState per field in complex forms.

Never reset forms automatically on unrelated query or WebSocket updates.

Never introduce React Hook Form.

## 8. WebSocket rules

- Maintain a centralized connection.
- Dispatch events by domain.
- Update only affected stores or query caches.
- Prevent duplicate subscriptions.
- Clean up listeners.
- Implement controlled reconnection.
- Preserve the last valid state during temporary disconnections.
- Resynchronize authoritative state after reconnecting.
- Isolate high-frequency events.

Never propagate every event through a global React Context.

Never invalidate the entire application after receiving an event.

Never create a WebSocket connection per component.

## 9. Rendering rules

- Preserve component identity.
- Use stable keys.
- Avoid nested component declarations.
- Avoid unnecessary remounts.
- Avoid redundant effects.
- Avoid duplicated derived state.
- Avoid unstable provider values.
- Preserve unchanged object references.
- Use memoization only when justified.
- Virtualize large lists when measurements justify it.
- Keep high-frequency subscriptions in leaf components.

Never disable StrictMode to hide defects.

Never use random values, timestamps or mutable playback state as component keys.

Do not assume that every React render causes a DOM update.

## 10. High-frequency updates

Progress, timers, playback position, volume, metrics and streaming events require isolated subscriptions.

A high-frequency update must not cause unrelated layouts, navigation, libraries, forms or queues to render unnecessarily.

Use local interpolation when appropriate.

Avoid global updates on every animation frame.

Preserve active user interactions during external updates.

## 11. Visual stability

Distinguish initial loading from background updates.

During background updates:

- Preserve existing content.
- Preserve component identity.
- Preserve scroll.
- Preserve focus.
- Preserve selection.
- Preserve modal state.
- Preserve form state.
- Preserve layout dimensions.

Reserve image dimensions.

Use tabular numbers for changing numeric values.

Avoid unnecessary animations.

Respect prefers-reduced-motion.

Do not replace stable content with skeletons during background fetching.

Do not recreate components to update individual properties.

## 12. Design system

Reuse existing components and design tokens.

Maintain consistent:

- Typography.
- Colors.
- Spacing.
- Borders.
- Shadows.
- Responsive behavior.
- Accessibility.
- Theme behavior.

Do not redesign unrelated interfaces.

Define stable visual states for loading, fetching, reconnecting, error, empty and ready.

## 13. Performance verification

Before implementing a change:

1. Identify the state owner.
2. Identify affected subscribers.
3. Identify potential remounts.
4. Identify high-frequency updates.
5. Identify existing reusable components.

After implementing a change:

1. Verify subscription granularity.
2. Verify component identity.
3. Verify loading transitions.
4. Verify WebSocket lifecycle.
5. Verify form stability.
6. Verify focus and scroll preservation.
7. Verify unrelated components remain unaffected.
8. Profile performance when modifying high-frequency components.

Do not claim performance improvements without evidence.

## 14. Regression prevention

When fixing performance defects, add regression tests where practical.

Validate:

- Unrelated component rendering.
- Unnecessary remounts.
- Duplicate listeners.
- Duplicate requests.
- Form resets.
- Focus loss.
- Scroll resets.
- Loading flickering.
- Layout shifts.
- High-frequency state propagation.

Reuse the existing test infrastructure.

## 15. Definition of done

A frontend change is complete only when:

- State ownership is explicit.
- Subscriptions are granular.
- Component responsibilities are clear.
- Existing functionality is preserved.
- No unnecessary state duplication exists.
- No unnecessary remounts are introduced.
- Visual stability is preserved.
- Existing API contracts are respected.
- Accessibility is preserved.
- Relevant regression tests pass.
- ESLint passes.
- Prettier passes.
- TypeScript passes.
- Build passes.

If a requirement cannot be verified, report it explicitly.

Do not bypass these requirements to deliver a feature faster.

## 16. Agent behavior

Read this skill before modifying frontend code.

Inspect existing implementations before creating new abstractions.

Prefer incremental changes.

Do not introduce architectural regressions.

Do not duplicate existing functionality.

Do not modify unrelated modules.

If an implementation conflicts with this skill, correct the implementation rather than weakening the skill.

This document is the canonical frontend engineering harness for all AI agents working on this project.
