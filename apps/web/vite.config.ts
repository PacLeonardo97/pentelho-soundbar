import { fileURLToPath } from "node:url";

import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [tailwindcss()],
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
