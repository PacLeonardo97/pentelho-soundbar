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
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        activity: fileURLToPath(new URL("./activity.html", import.meta.url)),
      },
      output: {
        manualChunks: {
          forms: ["@tanstack/react-form", "zod"],
          react: ["react", "react-dom", "react-router-dom"],
          query: ["@tanstack/react-query"],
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
