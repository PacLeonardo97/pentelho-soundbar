import { type BrowserContext, expect, type Page, test as base } from "@playwright/test";

export interface ExpectedHttpError {
  url: RegExp | string;
  status: number | number[];
  method?: string;
}

export interface RuntimeGuard {
  expectConsoleError: (pattern: RegExp | string) => void;
  expectConsoleWarning: (pattern: RegExp | string) => void;
  expectHttpError: (rule: ExpectedHttpError) => void;
  expectRequestFailure: (pattern: RegExp | string) => void;
  expectWebSocketError: (pattern: RegExp | string) => void;
  watchPage: (page: Page) => void;
  watchContext: (context: BrowserContext) => void;
  getProblems: () => string[];
  assertClean: () => void;
}

const REACT_CRITICAL_WARN_PATTERNS = [
  /Encountered two children with the same key/i,
  /Each child in a list should have a unique "key" prop/i,
  /Hydration failed/i,
  /Cannot update a component .* while rendering/i,
  /Maximum update depth exceeded/i,
];

const UNHANDLED_REJECTION_PREFIX = "[E2E_UNHANDLED_REJECTION]";

function matchesPattern(value: string, pattern: RegExp | string): boolean {
  return typeof pattern === "string" ? value.includes(pattern) : pattern.test(value);
}

export function attachRuntimeGuard(initialPage?: Page): RuntimeGuard {
  const unexpectedPageErrors: string[] = [];
  const unexpectedConsoleErrors: string[] = [];
  const unexpectedConsoleWarnings: string[] = [];
  const unexpectedHttpErrors: string[] = [];
  const unexpectedRequestFailures: string[] = [];
  const unexpectedWebSocketErrors: string[] = [];

  const allowedConsoleErrors: Array<RegExp | string> = [];
  const allowedConsoleWarnings: Array<RegExp | string> = [];
  const allowedHttpErrors: ExpectedHttpError[] = [];
  const allowedRequestFailures: Array<RegExp | string> = [];
  const allowedWebSocketErrors: Array<RegExp | string> = [];
  const matchedExpectedStatuses = new Set<number>();

  const watchedPages = new WeakSet<Page>();
  const watchedContexts = new WeakSet<BrowserContext>();

  const watchPage = (page: Page) => {
    if (watchedPages.has(page)) return;
    watchedPages.add(page);

    page.on("pageerror", (error) => {
      unexpectedPageErrors.push(`${error.name}: ${error.message}`);
    });

    page.on("console", (msg) => {
      const type = msg.type();
      const text = msg.text();

      if (type === "error") {
        if (text.startsWith(UNHANDLED_REJECTION_PREFIX)) {
          unexpectedPageErrors.push(text);

          return;
        }

        if (allowedConsoleErrors.some((p) => matchesPattern(text, p))) return;

        // Suppress Chromium's paired resource-status error ONLY for an HTTP status that actually matched an explicit rule.
        const statusMatch = /the server responded with a status of (\d{3})/.exec(text);
        if (statusMatch && matchedExpectedStatuses.has(Number(statusMatch[1]))) {
          return;
        }

        unexpectedConsoleErrors.push(text);
      } else if (type === "warning") {
        if (allowedConsoleWarnings.some((p) => matchesPattern(text, p))) return;
        if (REACT_CRITICAL_WARN_PATTERNS.some((p) => p.test(text))) {
          unexpectedConsoleWarnings.push(text);
        }
      }
    });

    page.on("requestfailed", (request) => {
      const errorText = request.failure()?.errorText ?? "unknown_request_failure";
      // Normal navigations/reloads abort in-flight subresources cleanly.
      if (errorText === "net::ERR_ABORTED") return;

      const url = request.url();
      const summary = `${request.method()} ${url} (${errorText})`;
      if (allowedRequestFailures.some((p) => matchesPattern(summary, p))) return;

      unexpectedRequestFailures.push(summary);
    });

    page.on("response", (response) => {
      const status = response.status();
      if (status < 400) return;

      const url = response.url();
      const isAppResource =
        url.includes("/api/") ||
        url.includes("/assets/") ||
        url.includes("/version.json") ||
        url.includes("/ws");
      if (!isAppResource) return;

      const method = response.request().method();
      const isAllowed = allowedHttpErrors.some((rule) => {
        const statuses = Array.isArray(rule.status) ? rule.status : [rule.status];
        const methodMatches = !rule.method || rule.method.toUpperCase() === method.toUpperCase();

        return methodMatches && statuses.includes(status) && matchesPattern(url, rule.url);
      });

      if (isAllowed) {
        matchedExpectedStatuses.add(status);
      } else {
        unexpectedHttpErrors.push(`HTTP ${status} ${method} ${url}`);
      }
    });

    page.on("websocket", (ws) => {
      ws.on("socketerror", (error) => {
        const summary = `${ws.url()} (${error})`;
        if (allowedWebSocketErrors.some((p) => matchesPattern(summary, p))) return;
        unexpectedWebSocketErrors.push(summary);
      });
    });
  };

  const watchContext = (context: BrowserContext) => {
    if (watchedContexts.has(context)) return;
    watchedContexts.add(context);

    void context.addInitScript((prefix: string) => {
      globalThis.addEventListener("unhandledrejection", (event) => {
        const reason =
          event.reason instanceof Error
            ? `${event.reason.name}: ${event.reason.message}`
            : String(event.reason);
        console.error(`${prefix} ${reason}`);
      });
    }, UNHANDLED_REJECTION_PREFIX);

    for (const existing of context.pages()) {
      watchPage(existing);
    }

    context.on("page", (newPage) => {
      watchPage(newPage);
    });
  };

  if (initialPage) {
    watchContext(initialPage.context());
    watchPage(initialPage);
  }

  const getProblems = (): string[] => {
    const problems: string[] = [];
    if (unexpectedPageErrors.length > 0) {
      problems.push(`Uncaught page/promise errors:\n  - ${unexpectedPageErrors.join("\n  - ")}`);
    }

    if (unexpectedConsoleErrors.length > 0) {
      problems.push(`Unexpected console.error:\n  - ${unexpectedConsoleErrors.join("\n  - ")}`);
    }

    if (unexpectedConsoleWarnings.length > 0) {
      problems.push(
        `Critical React/runtime warnings:\n  - ${unexpectedConsoleWarnings.join("\n  - ")}`,
      );
    }

    if (unexpectedHttpErrors.length > 0) {
      problems.push(`Unexpected HTTP 4xx/5xx:\n  - ${unexpectedHttpErrors.join("\n  - ")}`);
    }

    if (unexpectedRequestFailures.length > 0) {
      problems.push(
        `Unexpected request failures:\n  - ${unexpectedRequestFailures.join("\n  - ")}`,
      );
    }

    if (unexpectedWebSocketErrors.length > 0) {
      problems.push(
        `Unexpected WebSocket errors:\n  - ${unexpectedWebSocketErrors.join("\n  - ")}`,
      );
    }

    return problems;
  };

  return {
    expectConsoleError: (pattern) => {
      allowedConsoleErrors.push(pattern);
    },
    expectConsoleWarning: (pattern) => {
      allowedConsoleWarnings.push(pattern);
    },
    expectHttpError: (rule) => {
      allowedHttpErrors.push(rule);
    },
    expectRequestFailure: (pattern) => {
      allowedRequestFailures.push(pattern);
    },
    expectWebSocketError: (pattern) => {
      allowedWebSocketErrors.push(pattern);
    },
    watchPage,
    watchContext,
    getProblems,
    assertClean: () => {
      const problems = getProblems();
      expect(problems, problems.join("\n\n")).toEqual([]);
    },
  };
}

export const test = base.extend<{ guard: RuntimeGuard }>({
  guard: [
    async ({ context, page }, provide, testInfo) => {
      // In mocked mode, intercept /ws cleanly at context level so Vite never proxies to a dead :3030 backend.
      if (testInfo.project.name === "mocked") {
        await context.routeWebSocket(/\/ws(?:\?.*)?$/, (ws) => {
          ws.send(
            JSON.stringify({
              version: 1,
              epoch: "mock-epoch",
              topic: "system",
              seq: 0,
              event: "system.hello",
              data: { heartbeatIntervalMs: 30_000, topics: [] },
            }),
          );
          ws.onMessage((raw) => {
            try {
              const msg = JSON.parse(String(raw)) as { type?: string; topics?: string[] };
              if (msg.type === "subscribe") {
                ws.send(
                  JSON.stringify({
                    version: 1,
                    epoch: "mock-epoch",
                    topic: "system",
                    seq: 0,
                    event: "system.subscribed",
                    data: { topics: msg.topics ?? [], seqByTopic: {} },
                  }),
                );
              }
            } catch {
              // ignore malformed mock client frames
            }
          });
        });
      }

      const guard = attachRuntimeGuard(page);
      guard.watchContext(context);
      await provide(guard);
      guard.assertClean();
    },
    { auto: true },
  ],
});

export { expect };
