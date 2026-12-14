import { readFile } from "node:fs/promises";

import { writeOutput } from "./cli-output.mjs";

// eslint-disable-next-line security/detect-non-literal-fs-filename -- Read versioned Quality Gate configuration.
const config = JSON.parse(await readFile(new URL("../quality-gate.json", import.meta.url), "utf8"));

const host = process.env.SONAR_HOST_URL;
const project = process.env.SONAR_PROJECT_KEY;
const adminToken = process.env.SONAR_ADMIN_TOKEN;
const token = adminToken || process.env.SONAR_TOKEN;

function log(message) {
  writeOutput(`[Quality Gate] ${message}`);
}

async function api(path, parameters = {}, method = "GET") {
  const url = new URL(`${host.replace(/\/+$/, "")}/api/${path}`);

  const body = new URLSearchParams(parameters);

  if (method === "GET") {
    url.search = body.toString();
  }

  const response = await fetch(url, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: "application/json",
      ...(method === "POST"
        ? {
            "Content-Type": "application/x-www-form-urlencoded",
          }
        : {}),
    },
    body: method === "POST" ? body : undefined,
    signal: AbortSignal.timeout(15_000),
    redirect: "error",
  });

  if (!response.ok) {
    throw new Error(`${path}: HTTP ${response.status}`);
  }

  const content = await response.text();

  return content ? JSON.parse(content) : {};
}

async function showGate(name) {
  return api("qualitygates/show", { name });
}

async function getAssignedGate() {
  const result = await api("qualitygates/get_by_project", { project });

  return result.qualityGate;
}

async function resolveConditions() {
  const reference = await showGate("Sonar way");

  const available = new Set((reference.conditions ?? []).map((condition) => condition.metric));

  const resolved = [];

  for (const condition of config.conditions) {
    const metric = condition.metrics.find((candidate) => available.has(candidate));

    if (!metric) {
      throw new Error(`Unable to resolve Quality Gate metric: ${condition.metrics.join(", ")}`);
    }

    resolved.push({
      metric,
      op: condition.operator,
      error: condition.threshold,
    });
  }

  return resolved;
}

async function reconcileConditions(desired) {
  const gate = await showGate(config.name);

  const current = new Map(
    (gate.conditions ?? []).map((condition) => [condition.metric, condition]),
  );

  const expectedMetrics = new Set(desired.map((condition) => condition.metric));

  const unexpected = [...current.keys()].filter((metric) => !expectedMetrics.has(metric));

  if (unexpected.length > 0) {
    throw new Error(
      `Unexpected existing conditions: ${unexpected.join(
        ", ",
      )}. Review them manually before provisioning.`,
    );
  }

  for (const condition of desired) {
    const previous = current.get(condition.metric);

    if (
      previous &&
      previous.op === condition.op &&
      Number(previous.error) === Number(condition.error)
    ) {
      log(`${condition.metric}: already configured.`);
      continue;
    }

    if (!adminToken) {
      throw new Error("SONAR_ADMIN_TOKEN is required to update conditions.");
    }

    if (previous) {
      await api(
        "qualitygates/update_condition",
        {
          id: String(previous.id),
          ...condition,
        },
        "POST",
      );

      log(`${condition.metric}: updated.`);
    } else {
      await api(
        "qualitygates/create_condition",
        {
          gateName: config.name,
          ...condition,
        },
        "POST",
      );

      log(`${condition.metric}: created.`);
    }
  }
}

async function verifyConditions(desired) {
  const verified = await showGate(config.name);

  for (const expected of desired) {
    const actual = verified.conditions?.find((condition) => condition.metric === expected.metric);

    if (!actual || actual.op !== expected.op || Number(actual.error) !== Number(expected.error)) {
      throw new Error(`Condition verification failed: ${expected.metric}`);
    }
  }
}

async function provision() {
  if (!host || !project || !token) {
    throw new Error("SonarQube host, project and token are required.");
  }

  log(`Project: ${project}`);
  log(`Configuration: ${config.name}`);

  const desired = await resolveConditions();

  const { qualitygates } = await api("qualitygates/list");

  const existing = qualitygates.find((gate) => gate.name === config.name);

  if (!existing) {
    if (!adminToken) {
      throw new Error("SONAR_ADMIN_TOKEN is required to create the gate.");
    }

    await api("qualitygates/create", { name: config.name }, "POST");

    log("Custom Quality Gate created.");
  }

  await reconcileConditions(desired);

  await verifyConditions(desired);

  const assigned = await getAssignedGate();

  if (assigned?.name !== config.name) {
    if (!adminToken) {
      throw new Error("SONAR_ADMIN_TOKEN is required to assign the gate.");
    }

    await api(
      "qualitygates/select",
      {
        gateName: config.name,
        projectKey: project,
      },
      "POST",
    );

    log("Quality Gate assigned to project.");
  }

  const finalGate = await getAssignedGate();

  if (finalGate?.name !== config.name) {
    throw new Error("Unable to verify project Quality Gate assignment.");
  }

  log("All conditions verified.");
  log(`${config.name} is active.`);
}

try {
  await provision();
} catch (error) {
  console.error(`[Quality Gate] Provisioning failed: ${error.message}`);

  process.exitCode = 1;
}
