import n from "eslint-plugin-n";
import promise from "eslint-plugin-promise";
import security from "eslint-plugin-security";
import globals from "globals";
export default [
  {
    languageOptions: { globals: globals.node, sourceType: "module" },
    plugins: { n, security, promise },
    settings: { node: { version: ">=24" } },
    rules: {
      "n/no-deprecated-api": "error",
      "security/detect-child-process": "warn",
      "security/detect-non-literal-fs-filename": "warn",
      "promise/param-names": "error",
      "no-restricted-imports": ["error", { patterns: ["**/apps/web/**"] }],
    },
  },
];
