import { fileURLToPath } from "node:url";

import base from "@soundbot/code-style/eslint/base";
import node from "@soundbot/code-style/eslint/node";
import react from "@soundbot/code-style/eslint/react";
import ts from "@soundbot/code-style/eslint/typescript";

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
      "vendor/**",
      "apps/server/data/**",
      "logs/**",
      "tmp/**",
      "**/package-lock.json",
    ],
  },
  ...base,
  ...ts,
  ...scope(node, ["apps/server/**/*.{ts,js}", "**/*.mjs", "apps/web/vite.config.ts"]),
  ...scope(react, ["apps/web/src/**/*.{ts,tsx}"]),
];
