import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

const buildTime = new Date().toISOString();
const gitSha = (process.env.BUILD_GIT_SHA || process.env.GITHUB_SHA || "dev").slice(0, 12);
const buildVersion =
  gitSha !== "dev"
    ? `${gitSha}-${createHash("sha256").update(`${gitSha}:${buildTime}`).digest("hex").slice(0, 8)}`
    : `dev-${createHash("sha256").update(buildTime).digest("hex").slice(0, 8)}`;

export default defineConfig({
  define: {
    __APP_BUILD_VERSION__: JSON.stringify(buildVersion),
    __APP_BUILD_TIME__: JSON.stringify(buildTime),
  },
  plugins: [
    tailwindcss(),
    {
      name: "activity-dev-route",
      configureServer(server) {
        server.middlewares.use((req, res, next) => {
          if (req.url === "/version.json") {
            res.setHeader("Content-Type", "application/json; charset=utf-8");
            res.setHeader("Cache-Control", "no-store, must-revalidate");
            res.end(JSON.stringify({ version: buildVersion, builtAt: buildTime }));

            return;
          }

          if (req.url === "/activity" || req.url?.startsWith("/activity?")) {
            req.url = req.url.replace(/^\/activity/, "/activity.html");
          }

          next();
        });
      },
      generateBundle() {
        this.emitFile({
          type: "asset",
          fileName: "version.json",
          source: `${JSON.stringify({ version: buildVersion, builtAt: buildTime }, null, 2)}\n`,
        });
      },
    },
  ],
  // Expõe a flag DEBUG do .env para o frontend (import.meta.env.DEBUG).
  envPrefix: ["VITE_", "DEBUG"],
  envDir: fileURLToPath(new URL(".", import.meta.url)),
  resolve: {
    alias: {
      "@soundbot/shared": fileURLToPath(
        new URL("../../packages/shared/src/index.ts", import.meta.url),
      ),
    },
  },
  build: {
    rolldownOptions: {
      onLog(level, log, defaultHandler) {
        // Client-only SPA bundle: RSC "use client" directives from @tanstack/* and react-router are no-ops.
        if (
          level === "warn" &&
          log.code === "MODULE_LEVEL_DIRECTIVE" &&
          log.message.includes('"use client"')
        ) {
          return;
        }

        defaultHandler(level, log);
      },
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        activity: fileURLToPath(new URL("./activity.html", import.meta.url)),
      },
      output: {
        codeSplitting: {
          groups: [
            { name: "forms", test: /node_modules\/(@tanstack\/react-form|zod)\// },
            {
              name: "react",
              test: /node_modules\/(react|react-dom|react-router|react-router-dom)\//,
            },
            { name: "query", test: /node_modules\/@tanstack\/react-query\// },
          ],
        },
      },
    },
  },
  server: {
    port: 8080,
    ...(process.env.VITE_DISABLE_BACKEND_PROXY === "1"
      ? {}
      : {
          proxy: {
            "/api": process.env.VITE_PROXY_TARGET || "http://127.0.0.1:3030",
            "/ws": {
              target: (process.env.VITE_PROXY_TARGET || "http://127.0.0.1:3030").replace(
                /^http/,
                "ws",
              ),
              ws: true,
            },
          },
        }),
  },
});
