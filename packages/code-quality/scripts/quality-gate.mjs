import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import { writeOutput } from "./cli-output.mjs";

const QUALITY = fileURLToPath(new URL("../", import.meta.url));

const TASK_FILE = resolve(QUALITY, ".cache/scannerwork/report-task.txt");

const TIMEOUT_MS = 180_000;
const POLL_INTERVAL_MS = 2_000;

const COLORS = {
  red: "\x1b[1;31m",
  green: "\x1b[1;32m",
  yellow: "\x1b[1;33m",
  blue: "\x1b[1;34m",
  gray: "\x1b[90m",
  reset: "\x1b[0m",
};

const METRICS = {
  coverage: "Overall coverage",
  new_coverage: "New code coverage",
  duplicated_lines_density: "Overall duplication",
  new_duplicated_lines_density: "New code duplication",
  bugs: "Bugs",
  vulnerabilities: "Vulnerabilities",
  code_smells: "Code smells",
  security_hotspots: "Security hotspots",
  reliability_rating: "Reliability rating",
  security_rating: "Security rating",
  sqale_rating: "Maintainability rating",
};

function print(color, message) {
  writeOutput(`${COLORS[color]}${message}${COLORS.reset}`);
}

function separator() {
  print("gray", "─".repeat(50));
}

function parseProperties(content) {
  const entries = [];

  for (const line of content.split(/\r?\n/)) {
    const index = line.indexOf("=");

    if (index <= 0) continue;

    entries.push([line.slice(0, index).trim(), line.slice(index + 1).trim()]);
  }

  return Object.fromEntries(entries);
}

async function api(path, parameters = {}) {
  const host = process.env.SONAR_HOST_URL;
  const token = process.env.SONAR_TOKEN;

  if (!host || !token) {
    throw new Error("SONAR_HOST_URL and SONAR_TOKEN are required.");
  }

  const url = new URL(`${host.replace(/\/+$/, "")}/${path}`);

  for (const [key, value] of Object.entries(parameters)) {
    url.searchParams.set(key, value);
  }

  const response = await fetch(url, {
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: "application/json",
    },
    signal: AbortSignal.timeout(10_000),
    redirect: "error",
  });

  if (!response.ok) {
    throw new Error(`SonarQube API returned HTTP ${response.status}.`);
  }

  return response.json();
}

async function waitForAnalysis(taskId) {
  const deadline = Date.now() + TIMEOUT_MS;

  while (Date.now() < deadline) {
    const { task } = await api("api/ce/task", {
      id: taskId,
    });

    switch (task.status) {
      case "SUCCESS":
        if (!task.analysisId) {
          throw new Error("Analysis ID is missing.");
        }

        return task.analysisId;

      case "FAILED":
      case "CANCELED":
        throw new Error(`SonarQube processing ended with ${task.status}.`);

      case "PENDING":
      case "IN_PROGRESS":
        await delay(POLL_INTERVAL_MS);
        break;

      default:
        throw new Error(`Unknown task status: ${task.status}`);
    }
  }

  throw new Error("Timed out waiting for SonarQube processing.");
}

function formatValue(metric, value) {
  if (value === undefined || value === null) {
    return "N/A";
  }

  if (metric.includes("rating")) {
    return ["A", "B", "C", "D", "E"][Number(value) - 1] ?? value;
  }

  if (metric.includes("coverage") || metric.includes("density")) {
    return `${value}%`;
  }

  return value;
}

async function showQualityGate() {
  writeOutput();
  print("blue", "SONARQUBE · QUALITY GATE");
  separator();

  // eslint-disable-next-line security/detect-non-literal-fs-filename -- Read local scanner task metadata.
  const metadata = parseProperties(await readFile(TASK_FILE, "utf8"));

  if (!metadata.ceTaskId) {
    throw new Error("Compute Engine task ID is missing.");
  }

  print("blue", "Waiting for analysis processing...");

  const analysisId = await waitForAnalysis(metadata.ceTaskId);

  const { projectStatus } = await api("api/qualitygates/project_status", { analysisId });

  const passed = projectStatus.status === "OK";

  writeOutput();

  print(passed ? "green" : "yellow", `Quality Gate: ${projectStatus.status}`);

  separator();

  for (const condition of projectStatus.conditions ?? []) {
    const ok = condition.status === "OK";

    const name = METRICS[condition.metricKey] ?? condition.metricKey;

    const value = formatValue(condition.metricKey, condition.actualValue);

    const threshold = formatValue(condition.metricKey, condition.errorThreshold);

    print(ok ? "green" : "red", `${ok ? "✓" : "✗"} ${name}: ${value} (threshold: ${threshold})`);
  }

  separator();

  try {
    const { component } = await api("api/measures/component", {
      component: process.env.SONAR_PROJECT_KEY,
      metricKeys: Object.keys(METRICS).join(","),
    });

    for (const measure of component.measures ?? []) {
      const value = measure.value ?? measure.period?.value;

      writeOutput(
        `${METRICS[measure.metric] ?? measure.metric}: ` + formatValue(measure.metric, value),
      );
    }
  } catch (error) {
    print("yellow", `Additional metrics unavailable: ${error.message}`);
  }

  separator();

  if (!passed) {
    print("yellow", "Quality Gate did not pass. Development remains available.");
  } else {
    print("green", "Quality Gate passed.");
  }

  print("blue", `Dashboard: ${process.env.SONAR_HOST_URL}`);

  writeOutput();
}

try {
  await showQualityGate();
} catch (error) {
  print("yellow", `Quality Gate unavailable: ${error.message}`);

  print("gray", "Development remains available.");

  process.exitCode = 1;
}
