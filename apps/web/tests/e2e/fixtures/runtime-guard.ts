import { expect, type Page, test as base } from "@playwright/test";

export interface ExpectedHttpError {
  url: RegExp | string;
  status: number | number[];
}

export interface RuntimeGuard {
  expectConsoleError: (pattern: RegExp | string) => void;
  expectHttpError: (rule: ExpectedHttpError) => void;
  assertClean: () => void;
}

const REACT_CRITICAL_WARN_PATTERNS = [
  /Encountered two children with the same key/i,
  /Each child in a list should have a unique "key" prop/i,
  /Hydration failed/i,
  /Cannot update a component .* while rendering/i,
  /Maximum update depth exceeded/i,
];

function matchesPattern(value: string, pattern: RegExp | string): boolean {
  return typeof pattern === "string" ? value.includes(pattern) : pattern.test(value);
}

export function attachRuntimeGuard(page: Page): RuntimeGuard {
  const unexpectedPageErrors: string[] = [];
  const unexpectedConsoleErrors: string[] = [];
  const unexpectedConsoleWarnings: string[] = [];
  const unexpectedHttpErrors: string[] = [];

  const allowedConsoleErrors: Array<RegExp | string> = [];
  const allowedHttpErrors: ExpectedHttpError[] = [];

  page.on("pageerror", (error) => {
    unexpectedPageErrors.push(`${error.name}: ${error.message}`);
  });

  page.on("console", (msg) => {
    const type = msg.type();
    const text = msg.text();

    if (type === "error") {
      if (allowedConsoleErrors.some((p) => matchesPattern(text, p))) return;
      // Ignore browser's generic network error log ONLY when an expected HTTP error rule matched
      if (
        text.includes("Failed to load resource: the server responded with a status of") &&
        allowedHttpErrors.length > 0
      ) {
        return;
      }

      unexpectedConsoleErrors.push(text);
    } else if (type === "warning") {
      if (REACT_CRITICAL_WARN_PATTERNS.some((p) => p.test(text))) {
        unexpectedConsoleWarnings.push(text);
      }
    }
  });

  page.on("response", (response) => {
    const status = response.status();
    if (status < 400) return;

    const url = response.url();
    // Only monitor app API and static asset responses (ignore unrelated external URLs)
    if (!url.includes("/api/") && !url.includes("/assets/")) return;

    const isAllowed = allowedHttpErrors.some((rule) => {
      const statuses = Array.isArray(rule.status) ? rule.status : [rule.status];

      return statuses.includes(status) && matchesPattern(url, rule.url);
    });
    if (!isAllowed) {
      unexpectedHttpErrors.push(`HTTP ${status} ${response.request().method()} ${url}`);
    }
  });

  return {
    expectConsoleError: (pattern) => {
      allowedConsoleErrors.push(pattern);
    },
    expectHttpError: (rule) => {
      allowedHttpErrors.push(rule);
    },
    assertClean: () => {
      const problems: string[] = [];
      if (unexpectedPageErrors.length > 0) {
        problems.push(`Uncaught page errors:\n  - ${unexpectedPageErrors.join("\n  - ")}`);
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

      expect(problems, problems.join("\n\n")).toEqual([]);
    },
  };
}

export const test = base.extend<{ guard: RuntimeGuard }>({
  guard: async ({ page }, provide) => {
    const guard = attachRuntimeGuard(page);
    await provide(guard);
    guard.assertClean();
  },
});

export { expect };
