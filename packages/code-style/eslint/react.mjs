import { fixupPluginRules } from "@eslint/compat";
import a11y from "eslint-plugin-jsx-a11y";
import react from "eslint-plugin-react";
import hooks from "eslint-plugin-react-hooks";
import refresh from "eslint-plugin-react-refresh";
import globals from "globals";
export default [
  {
    files: ["**/*.tsx", "**/*.ts"],
    languageOptions: { globals: globals.browser },
    plugins: {
      react: fixupPluginRules(react),
      "react-hooks": hooks,
      "react-refresh": refresh,
      "jsx-a11y": fixupPluginRules(a11y),
    },
    settings: { react: { version: "detect" } },
    rules: {
      ...react.configs.recommended.rules,
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "warn",
      ...a11y.configs.recommended.rules,
      "jsx-a11y/media-has-caption": ["error", { audio: [] }],
      "react/react-in-jsx-scope": "off",
      "react/prop-types": "off",
      "react-refresh/only-export-components": ["warn", { allowConstantExport: true }],
      "no-restricted-imports": ["error", { patterns: ["node:*", "**/apps/server/**"] }],
    },
  },
];
