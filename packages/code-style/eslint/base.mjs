import js from "@eslint/js";
import stylistic from "@stylistic/eslint-plugin";
import prettier from "eslint-config-prettier/flat";
import importX from "eslint-plugin-import-x";
import sort from "eslint-plugin-simple-import-sort";
import unicorn from "eslint-plugin-unicorn";
import unused from "eslint-plugin-unused-imports";
export default [
  js.configs.recommended,
  {
    plugins: {
      "simple-import-sort": sort,
      "unused-imports": unused,
      "@stylistic": stylistic,
      "import-x": importX,
      unicorn,
    },
    rules: {
      "simple-import-sort/imports": "error",
      "simple-import-sort/exports": "error",
      "unused-imports/no-unused-imports": "error",
      "no-unused-vars": "off",
      "unused-imports/no-unused-vars": [
        "warn",
        { varsIgnorePattern: "^_", argsIgnorePattern: "^_", args: "after-used" },
      ],
      "no-console": ["warn", { allow: ["warn", "error"] }],
      "no-debugger": "warn",
      "prefer-const": "error",
      eqeqeq: ["error", "always"],
      "no-var": "error",
      complexity: ["warn", 20],
      "import-x/no-duplicates": "error",
      "import-x/no-cycle": "error",
      "import-x/no-unresolved": "error",
      "unicorn/prefer-node-protocol": "error",
    },
  },
  prettier,
  {
    rules: {
      "@stylistic/padding-line-between-statements": [
        "error",
        { blankLine: "always", prev: "*", next: ["const", "let", "var"] },
        { blankLine: "any", prev: ["const", "let", "var"], next: ["const", "let", "var"] },
        { blankLine: "always", prev: "*", next: ["for", "while", "do"] },
        { blankLine: "always", prev: "*", next: "return" },
        { blankLine: "always", prev: "block-like", next: "*" },
      ],
    },
  },
];
