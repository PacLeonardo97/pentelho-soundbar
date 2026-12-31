import { attachRuntimeGuard, expect, test } from "./fixtures/runtime-guard";

test.describe("Runtime Guard Self-Tests", () => {
  test("detects uncaught JS error, unhandled promise rejection, console.error, React duplicate key warning, and unexpected HTTP 500", async ({
    browser,
  }) => {
    const context = await browser.newContext();
    const page = await context.newPage();
    const localGuard = attachRuntimeGuard(page);

    try {
      await page.route("**/api/self-test-500", (route) =>
        route.fulfill({
          status: 500,
          contentType: "application/json",
          body: JSON.stringify({ error: "boom" }),
        }),
      );

      await page.goto("/tests/e2e/harness.html");

      // 1. Trigger uncaught pageerror
      await page.evaluate(() => {
        setTimeout(() => {
          throw new Error("synthetic uncaught page error");
        }, 0);
      });

      // 2. Trigger unhandled promise rejection
      await page.evaluate(() => {
        void Promise.reject(new Error("synthetic unhandled rejection"));
      });

      // 3. Trigger unexpected console.error and React duplicate key warning
      await page.evaluate(() => {
        console.error("synthetic console error");
        console.warn("Encountered two children with the same key, `tts:elevenlabs`.");
      });

      // 4. Trigger unexpected HTTP 500 on /api/
      await page.evaluate(async () => {
        await fetch("/api/self-test-500");
      });

      await page.waitForTimeout(100);

      const problems = localGuard.getProblems();
      const joined = problems.join("\n");
      expect(joined).toContain("synthetic uncaught page error");
      expect(joined).toContain("synthetic unhandled rejection");
      expect(joined).toContain("synthetic console error");
      expect(joined).toContain("Encountered two children with the same key");
      expect(joined).toContain("HTTP 500 GET");
      expect(() => localGuard.assertClean()).toThrow();
    } finally {
      await context.close();
    }
  });

  test("monitors secondary pages opened inside the same context and respects narrow HTTP error allow-rules", async ({
    browser,
  }) => {
    const context = await browser.newContext();
    const pageA = await context.newPage();
    const localGuard = attachRuntimeGuard(pageA);

    try {
      localGuard.expectHttpError({ url: "/api/expected-404", status: 404, method: "GET" });

      await context.route("**/api/expected-404", (route) =>
        route.fulfill({ status: 404, contentType: "application/json", body: "{}" }),
      );

      const pageB = await context.newPage();
      await pageB.goto("/tests/e2e/harness.html");

      // Allowed 404 must pass cleanly
      await pageB.evaluate(async () => {
        await fetch("/api/expected-404");
      });
      await pageB.waitForTimeout(50);
      expect(localGuard.getProblems()).toEqual([]);

      // Unexpected console.error on secondary pageB must be caught
      await pageB.evaluate(() => {
        console.error("secondary page failure");
      });
      await pageB.waitForTimeout(50);
      expect(localGuard.getProblems().join("\n")).toContain("secondary page failure");
    } finally {
      await context.close();
    }
  });
});
