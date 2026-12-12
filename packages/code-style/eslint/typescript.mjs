import { fileURLToPath } from "node:url";

import { createTypeScriptImportResolver } from "eslint-import-resolver-typescript";
import ts from "typescript-eslint";

const repositoryRoot = fileURLToPath(new URL("../../../", import.meta.url));
const projects = ["apps/web/tsconfig.eslint.json", "packages/shared/tsconfig.json"].map((path) =>
  fileURLToPath(new URL(path, new URL("../../../", import.meta.url))),
);
export default [
  {
    files: ["**/*.ts", "**/*.tsx"],
    languageOptions: {
      parser: ts.parser,
      parserOptions: {
        tsconfigRootDir: repositoryRoot,
        project: projects,
      },
    },
    plugins: { "@typescript-eslint": ts.plugin },
    settings: {
      "import-x/resolver-next": [
        createTypeScriptImportResolver({
          project: fileURLToPath(
            new URL("tsconfig.eslint.json", new URL("../../../", import.meta.url)),
          ),
        }),
      ],
    },
    rules: {
      "no-undef": "off",
      "@typescript-eslint/no-unused-vars": "off",
      "@typescript-eslint/consistent-type-imports": [
        "error",
        { prefer: "type-imports", fixStyle: "inline-type-imports" },
      ],
      "@typescript-eslint/no-explicit-any": "warn",
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": [
        "error",
        { checksVoidReturn: { attributes: false } },
      ],
      "@typescript-eslint/await-thenable": "error",
      "@typescript-eslint/switch-exhaustiveness-check": "error",
      "@typescript-eslint/no-deprecated": "error",
    },
  },
];
