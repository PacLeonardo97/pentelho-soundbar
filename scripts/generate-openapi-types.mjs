#!/usr/bin/env node
/**
 * Zero-dependency OpenAPI 3.1 -> TypeScript generator for Pentelho Soundbar.
 * Reads `packages/shared/openapi.json` (exported from Rust Utoipa `ApiDoc`)
 * and emits `packages/shared/src/generated/openapi-types.ts`.
 *
 * Usage:
 *   node scripts/generate-openapi-types.mjs          # write generated file
 *   node scripts/generate-openapi-types.mjs --check  # exit 1 if out of date
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");
const inputPath = path.join(repoRoot, "packages/shared/openapi.json");
const outputPath = path.join(repoRoot, "packages/shared/src/generated/openapi-types.ts");
const checkOnly = process.argv.includes("--check");

function quoteProp(name) {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) ? name : JSON.stringify(name);
}

function refToType(ref) {
  const prefix = "#/components/schemas/";
  if (typeof ref === "string" && ref.startsWith(prefix)) {
    const name = ref.slice(prefix.length);

    return `components["schemas"][${JSON.stringify(name)}]`;
  }

  return "unknown";
}

function objectSchemaToTs(schema, indent) {
  const props =
    schema.properties && typeof schema.properties === "object" ? schema.properties : null;
  const required = new Set(Array.isArray(schema.required) ? schema.required : []);
  if (props && Object.keys(props).length > 0) {
    const pad = " ".repeat(indent + 2);
    const closePad = " ".repeat(indent);
    const lines = Object.keys(props)
      .sort()
      .map((key) => {
        const optional = required.has(key) ? "" : "?";
        const propTs = schemaToTs(props[key], indent + 2);

        return `${pad}${quoteProp(key)}${optional}: ${propTs};`;
      });

    return `{\n${lines.join("\n")}\n${closePad}}`;
  }

  if (schema.additionalProperties && typeof schema.additionalProperties === "object") {
    return `Record<string, ${schemaToTs(schema.additionalProperties, indent)}>`;
  }

  return schema.type === "object" || schema.additionalProperties === true
    ? "Record<string, unknown>"
    : "unknown";
}

function primitiveOrCollectionToTs(schema, indent) {
  if (schema.type === "string") return "string";
  if (schema.type === "integer" || schema.type === "number") return "number";
  if (schema.type === "boolean") return "boolean";
  if (schema.type === "null") return "null";
  if (schema.type === "array") {
    const itemType = schema.items ? schemaToTs(schema.items, indent) : "unknown";

    return itemType.includes(" | ") || itemType.includes(" & ")
      ? `(${itemType})[]`
      : `${itemType}[]`;
  }

  return objectSchemaToTs(schema, indent);
}

function schemaToTs(schema, indent = 0) {
  if (!schema || typeof schema !== "object") return "unknown";
  if (typeof schema.$ref === "string") return refToType(schema.$ref);

  if (Array.isArray(schema.oneOf) && schema.oneOf.length > 0) {
    return schema.oneOf.map((s) => schemaToTs(s, indent)).join(" | ");
  }

  if (Array.isArray(schema.anyOf) && schema.anyOf.length > 0) {
    return schema.anyOf.map((s) => schemaToTs(s, indent)).join(" | ");
  }

  if (Array.isArray(schema.allOf) && schema.allOf.length > 0) {
    return schema.allOf.map((s) => schemaToTs(s, indent)).join(" & ");
  }

  if (Array.isArray(schema.enum) && schema.enum.length > 0) {
    return schema.enum.map((v) => JSON.stringify(v)).join(" | ");
  }

  if (Array.isArray(schema.type)) {
    const types = schema.type.map((t) =>
      t === "null" ? "null" : schemaToTs({ ...schema, type: t }, indent),
    );

    return [...new Set(types)].join(" | ");
  }

  const base = primitiveOrCollectionToTs(schema, indent);

  return schema.nullable === true && !base.includes("null") ? `${base} | null` : base;
}

function extractJsonContent(obj) {
  const content = obj?.content;
  if (!content || typeof content !== "object") return null;
  if (content["application/json"]?.schema) return content["application/json"].schema;
  if (content["text/plain"]?.schema) return { type: "string" };

  return null;
}

function generate(spec) {
  const schemas = spec?.components?.schemas ?? {};
  const paths = spec?.paths ?? {};

  const schemaLines = Object.keys(schemas)
    .sort()
    .map((name) => `    ${quoteProp(name)}: ${schemaToTs(schemas[name], 4)};`);

  const methods = ["get", "post", "put", "patch", "delete"];
  const pathLines = [];

  for (const routePath of Object.keys(paths).sort()) {
    const item = paths[routePath] ?? {};
    const opLines = [];

    for (const method of methods) {
      const op = item[method];
      if (!op) continue;

      const reqSchema = extractJsonContent(op.requestBody);
      const reqLine = reqSchema ? `        requestBody: ${schemaToTs(reqSchema, 8)};\n` : "";
      const responses = op.responses ?? {};
      const respLines = Object.keys(responses)
        .sort()
        .map((code) => {
          const respSchema = extractJsonContent(responses[code]);
          const tsType = respSchema ? schemaToTs(respSchema, 10) : "unknown";

          return `          ${quoteProp(code)}: ${tsType};`;
        });
      opLines.push(
        `      ${method}: {\n${reqLine}        responses: {\n${respLines.join("\n")}\n        };\n      };`,
      );
    }

    if (opLines.length > 0) {
      pathLines.push(`  ${JSON.stringify(routePath)}: {\n${opLines.join("\n")}\n  };`);
    }
  }

  return `// Auto-generated from Utoipa OpenAPI specification. Do not edit manually.
// Regenerate via: npm run openapi:generate

export interface components {
  schemas: {
${schemaLines.join("\n")}
  };
}

export interface paths {
${pathLines.join("\n")}
}

export type Schema<K extends keyof components["schemas"]> = components["schemas"][K];
export type ApiMethod = "get" | "post" | "put" | "patch" | "delete";
export type ApiPath = keyof paths;

export type ApiResponse<P extends ApiPath, M extends ApiMethod> = paths[P] extends Record<
  M,
  { responses: infer R }
>
  ? R extends { "200": infer T }
    ? T
    : R extends { "201": infer T }
      ? T
      : unknown
  : never;

export type ApiRequestBody<P extends ApiPath, M extends ApiMethod> = paths[P] extends Record<
  M,
  { requestBody: infer B }
>
  ? B
  : undefined;
`;
}

if (!fs.existsSync(inputPath)) {
  console.error(`Missing OpenAPI spec at ${inputPath}. Run soundbot-server --dump-openapi first.`);
  process.exit(1);
}

const spec = JSON.parse(fs.readFileSync(inputPath, "utf8"));
const generated = generate(spec);

if (checkOnly) {
  const existing = fs.existsSync(outputPath) ? fs.readFileSync(outputPath, "utf8") : "";
  if (existing !== generated) {
    console.error(`OpenAPI TypeScript types are out of date: ${outputPath}`);
    process.exit(1);
  }

  process.stdout.write("OpenAPI TypeScript types are up to date.\n");
  process.exit(0);
}

fs.mkdirSync(path.dirname(outputPath), { recursive: true });
fs.writeFileSync(outputPath, generated, "utf8");
process.stdout.write(
  `Generated ${outputPath} (${Object.keys(spec.paths ?? {}).length} paths, ${Object.keys(spec.components?.schemas ?? {}).length} schemas).\n`,
);
