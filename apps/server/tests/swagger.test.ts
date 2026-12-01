import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import type { OpenAPIV3 } from "openapi-types";

process.env.DATA_PATH = mkdtempSync(join(tmpdir(), "soundbot-swagger-"));
process.env.NODE_ENV = "test";
process.env.LOG_LEVEL = "silent";
process.env.ADMIN_PASSWORD = "fixture-password";
process.env.JWT_SECRET = "fixture-secret";

const { createApp } = await import("../src/app.js");
const { db } = await import("../src/core.js");

const HTTP_METHODS = ["get", "post", "put", "patch", "delete"] as const;

function hasJsonExample(response: OpenAPIV3.ResponseObject) {
  const json = response.content?.["application/json"];
  if (!json) return false;

  return json.example !== undefined || Boolean(json.examples && Object.keys(json.examples).length);
}

function operations(spec: OpenAPIV3.Document) {
  const result: Array<{ label: string; operation: OpenAPIV3.OperationObject }> = [];

  for (const [path, pathItem] of Object.entries(spec.paths ?? {}))
    for (const method of HTTP_METHODS) {
      const operation = pathItem?.[method];
      if (operation) result.push({ label: `${method.toUpperCase()} ${path}`, operation });
    }

  return result;
}

function assertResponses(label: string, responses: OpenAPIV3.ResponsesObject) {
  const codes = Object.keys(responses);
  const success = codes.filter((code) => /^(?:101|2\d\d)$/.test(code));
  assert.ok(success.length > 0, `${label} deve documentar resposta de sucesso`);

  for (const code of success) {
    const entry = responses[code] as OpenAPIV3.ResponseObject;
    if (entry.content?.["application/json"])
      assert.ok(hasJsonExample(entry), `${label} (${code}) deve conter exemplo JSON`);
  }

  if (label === "GET /api/health") return;

  const errors = codes.filter((code) => /^[45]\d\d$/.test(code));
  assert.ok(errors.length > 0, `${label} deve documentar respostas de erro`);

  for (const code of errors)
    assert.ok(
      hasJsonExample(responses[code] as OpenAPIV3.ResponseObject),
      `${label} (${code}) deve conter exemplo de erro JSON`,
    );
}

function assertOperation(
  label: string,
  operation: OpenAPIV3.OperationObject,
  declaredTags: Set<string>,
  usedTags: Set<string>,
) {
  assert.ok(operation.tags?.length, `${label} deve pertencer a pelo menos uma seção (tag)`);

  for (const tag of operation.tags) {
    assert.ok(declaredTags.has(tag), `${label} usa tag não declarada: ${tag}`);
    usedTags.add(tag);
  }

  assert.ok(operation.summary?.trim(), `${label} deve possuir summary`);
  assert.ok(operation.description?.trim(), `${label} deve possuir description`);
  assertResponses(label, operation.responses ?? {});
}

void test("Swagger OpenAPI agrupa 100% das rotas em seções com exemplos de sucesso e erro", async () => {
  const { app } = await createApp();
  try {
    const response = await app.inject({ method: "GET", url: "/docs/json" });
    assert.equal(response.statusCode, 200);

    const spec = response.json<OpenAPIV3.Document>();
    assert.equal(spec.openapi, "3.0.3");
    assert.ok(spec.components?.securitySchemes?.cookieAuth);

    const declaredTags = new Set((spec.tags ?? []).map((tag) => tag.name));
    const usedTags = new Set<string>();
    const all = operations(spec);

    for (const { label, operation } of all)
      assertOperation(label, operation, declaredTags, usedTags);

    assert.ok(all.length >= 60, `Esperava >= 60 operações documentadas, veio ${all.length}`);
    assert.deepEqual([...usedTags].sort(), [...declaredTags].sort());

    const login = spec.paths?.["/api/auth/login"]?.post;
    assert.deepEqual(login?.tags, ["Auth"]);
    assert.deepEqual(login?.security, []);
    assert.ok(login?.responses?.["200"]);
    assert.ok(login?.responses?.["401"]);
    assert.deepEqual(spec.paths?.["/api/auth/me"]?.get?.security, [{ cookieAuth: [] }]);

    assert.equal((await app.inject({ method: "GET", url: "/docs/" })).statusCode, 200);
  } finally {
    await app.close();
    db.close();
  }
});
