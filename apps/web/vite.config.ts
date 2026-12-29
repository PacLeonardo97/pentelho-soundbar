import { fileURLToPath } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [
    tailwindcss(),
    {
      name: "activity-dev-route",
      configureServer(server) {
        server.middlewares.use((req, _res, next) => {
          if (req.url === "/activity" || req.url?.startsWith("/activity?")) {
            req.url = req.url.replace(/^\/activity/, "/activity.html");
          }

          next();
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
    proxy: {
      "/api": "http://localhost:3030",
      "/ws": { target: "ws://localhost:3030", ws: true },
    },
  },
});
