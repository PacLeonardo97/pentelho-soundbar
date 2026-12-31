import { fileURLToPath } from "node:url";

import base from "@soundbot/code-style/eslint/base";
import node from "@soundbot/code-style/eslint/node";
import react from "@soundbot/code-style/eslint/react";
import ts from "@soundbot/code-style/eslint/typescript";
import ui from "@soundbot/code-style/eslint/ui";

const repositoryRoot = fileURLToPath(new URL("./", import.meta.url));
const scope = (configs, files) => configs.map((c) => ({ ...c, basePath: repositoryRoot, files }));

export default [
  {
    ignores: [
      "**/node_modules/**",
      "**/dist/**",
      "**/build/**",
      "**/out/**",
      "**/coverage/**",
      "**/.cache/**",
      "**/.vite/**",
      "**/.turbo/**",
      "**/*.tsbuildinfo",
      "apps/server-rust/target/**",
      "apps/server-rust/data/**",
      "logs/**",
      "tmp/**",
      "**/package-lock.json",
      "apps/server-rust/.venv/**",
      "apps/web/playwright-report/**",
      "apps/web/test-results/**",
    ],
  },
  ...base,
  ...ts,
  ...scope(node, [
    "**/*.mjs",
    "apps/web/vite.config.ts",
    "apps/web/vitest.config.ts",
    "apps/web/playwright.config.ts",
    "apps/web/tests/e2e/**/*.ts",
  ]),
  ...scope(react, [
    "apps/web/src/**/*.{ts,tsx}",
    "apps/web/tests/unit/**/*.{ts,tsx}",
    "apps/web/tests/components/**/*.{ts,tsx}",
  ]),

  ...ui.map((config) => ({
    ...config,
    basePath: repositoryRoot,
  })),
];
