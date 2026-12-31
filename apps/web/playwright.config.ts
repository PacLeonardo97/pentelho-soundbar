import { defineConfig, devices } from "@playwright/test";

// Default mode runs both deterministic mocked and real-backend suites.
const mode = (process.env.E2E_MODE ?? "all").toLowerCase();
const mockedPort = Number(process.env.PLAYWRIGHT_PORT ?? 4179);
const realPort = Number(process.env.PLAYWRIGHT_REAL_PORT ?? 4180);
const backendPort = Number(process.env.E2E_BACKEND_PORT ?? 3039);

const mockedBaseURL = `http://127.0.0.1:${mockedPort}`;
const realBaseURL = `http://127.0.0.1:${realPort}`;

const includeMocked = mode === "mocked" || mode === "all";
const includeReal = mode === "real" || mode === "all" || mode === "soak" || mode === "external";

const projects = [];
const webServers = [];

if (includeMocked) {
  projects.push({
    name: "mocked",
    testIgnore: ["**/real/**", "**/soak/**", "**/external/**"],
    use: {
      ...devices["Desktop Chrome"],
      baseURL: mockedBaseURL,
    },
  });
  webServers.push({
    command: `VITE_DISABLE_BACKEND_PROXY=1 npx vite --bypass-lock --host 127.0.0.1 --port ${mockedPort} --strictPort`,
    url: `${mockedBaseURL}/tests/e2e/harness.html`,
    reuseExistingServer: !process.env.CI,
    timeout: 30_000,
  });
}

if (includeReal) {
  const testMatch =
    mode === "soak"
      ? ["**/soak/**/*.spec.ts"]
      : mode === "external"
        ? ["**/external/**/*.spec.ts"]
        : ["**/real/**/*.spec.ts"];

  projects.push({
    name: mode === "soak" ? "soak" : mode === "external" ? "external" : "real",
    testMatch,
    // Real E2E suites share one isolated SQLite backend; run spec files serially for determinism.
    fullyParallel: false,
    use: {
      ...devices["Desktop Chrome"],
      baseURL: realBaseURL,
    },
  });

  webServers.push(
    {
      command: "node tests/e2e/fixtures/real-backend-server.mjs",
      url: `http://127.0.0.1:${backendPort}/api/ready`,
      reuseExistingServer: false,
      // Allow enough time for incremental Cargo compilation in CI/local runs.
      timeout: 300_000,
    },
    {
      command: `VITE_PROXY_TARGET=http://127.0.0.1:${backendPort} npx vite --bypass-lock --host 127.0.0.1 --port ${realPort} --strictPort`,
      url: `${realBaseURL}/version.json`,
      reuseExistingServer: false,
      timeout: 30_000,
    },
  );
}

export default defineConfig({
  testDir: "./tests/e2e",
  testMatch: "**/*.spec.ts",
  outputDir: process.env.E2E_RESULTS_DIR || "test-results",
  fullyParallel: mode === "mocked",
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  workers: includeReal ? 1 : process.env.CI ? 2 : 3,
  timeout: mode === "soak" ? 3_700_000 : 60_000,
  expect: {
    timeout: 8_000,
  },
  reporter:
    process.env.E2E_BLOB_REPORT === "1"
      ? [["list"], ["blob", { outputDir: process.env.E2E_BLOB_DIR || "blob-report" }]]
      : [
          ["list"],
          ["html", { open: "never", outputFolder: "playwright-report" }],
          ["json", { outputFile: "test-results/results.json" }],
        ],
  use: {
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "retain-on-failure",
    headless: true,
  },
  projects,
  webServer: webServers,
});
