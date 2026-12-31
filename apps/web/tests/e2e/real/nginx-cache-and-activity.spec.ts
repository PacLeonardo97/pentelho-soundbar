import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { expect, test } from "../fixtures/runtime-guard";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webRoot = path.resolve(__dirname, "../../..");
const distDir = path.join(webRoot, "dist");
const privateConfTemplate = path.join(webRoot, "nginx.conf");
const activityConfTemplate = path.join(webRoot, "nginx-activity.conf");
const backendPort = Number(process.env.E2E_BACKEND_PORT ?? 3039);
const privatePort = Number(process.env.E2E_NGINX_PRIVATE_PORT ?? 4181);
const activityPort = Number(process.env.E2E_NGINX_ACTIVITY_PORT ?? 4182);

function hasNginxBinary(): boolean {
  try {
    execFileSync("nginx", ["-v"], { stdio: "ignore" });

    return true;
  } catch {
    return false;
  }
}

function adaptServerBlock(raw: string, listenPort: number, rootDir: string): string {
  return raw
    .replace(/listen\s+\d+;/g, `listen 127.0.0.1:${listenPort};`)
    .replace(/root\s+\/usr\/share\/nginx\/(?:html|activity);/g, `root ${rootDir};`)
    .replace(
      /http:\/\/(?:teamspeak-soundbot-server|backend):3030/g,
      `http://127.0.0.1:${backendPort}`,
    );
}

async function waitForUrl(
  url: string,
  proc: ReturnType<typeof spawn>,
  getLogs: () => string,
  timeoutMs = 10_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    if (proc.exitCode !== null) {
      throw new Error(
        `Nginx exited prematurely with code ${proc.exitCode} while waiting for ${url}.\nLogs:\n${getLogs()}`,
      );
    }

    try {
      const res = await fetch(url);
      if (res.status > 0) return;
    } catch {
      // Nginx still binding
    }

    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  throw new Error(
    `Nginx listener did not respond at ${url} within ${timeoutMs}ms.\nLogs:\n${getLogs()}`,
  );
}

test.describe("Real Nginx + Compiled Bundle — Cache Policy, Versioning, and Activity Isolation", () => {
  test("enforces real HTTP cache headers, 404 no-store, /api/voice-triggers proxy, and Activity default-deny isolation", async ({
    request,
  }) => {
    const nginxAvailable = hasNginxBinary();
    const distBuilt = fs.existsSync(path.join(distDir, "index.html"));

    test.skip(
      !nginxAvailable || !distBuilt,
      `Requires nginx binary (found=${String(nginxAvailable)}) and compiled frontend dist/ (found=${String(distBuilt)}; run npm run build -w @soundbot/web)`,
    );

    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "soundbot-e2e-nginx-"));
    const activityRoot = path.join(tmpDir, "activity-root");
    const confPath = path.join(tmpDir, "nginx.conf");
    const pidPath = path.join(tmpDir, "nginx.pid");
    const errorLogPath = path.join(tmpDir, "error.log");
    const accessLogPath = path.join(tmpDir, "access.log");
    const clientTemp = path.join(tmpDir, "client_body");
    const proxyTemp = path.join(tmpDir, "proxy");
    const fastcgiTemp = path.join(tmpDir, "fastcgi");
    const uwsgiTemp = path.join(tmpDir, "uwsgi");
    const scgiTemp = path.join(tmpDir, "scgi");

    for (const d of [activityRoot, clientTemp, proxyTemp, fastcgiTemp, uwsgiTemp, scgiTemp]) {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- temp directory created via mkdtempSync
      fs.mkdirSync(d, { recursive: true });
    }

    // Mirror Dockerfile packaging for /usr/share/nginx/activity (activity.html -> index.html + version.json + assets)

    fs.copyFileSync(path.join(distDir, "activity.html"), path.join(activityRoot, "index.html"));

    fs.copyFileSync(path.join(distDir, "version.json"), path.join(activityRoot, "version.json"));

    fs.cpSync(path.join(distDir, "assets"), path.join(activityRoot, "assets"), { recursive: true });

    const privateBlock = adaptServerBlock(
      fs.readFileSync(privateConfTemplate, "utf8"),
      privatePort,
      distDir,
    );
    const activityBlock = adaptServerBlock(
      fs.readFileSync(activityConfTemplate, "utf8"),
      activityPort,
      activityRoot,
    );

    const masterConf = [
      "daemon off;",
      `pid ${pidPath};`,
      `error_log ${errorLogPath} warn;`,
      "events { worker_connections 128; }",
      "http {",
      "  default_type application/octet-stream;",
      `  access_log ${accessLogPath};`,
      `  client_body_temp_path ${clientTemp};`,
      `  proxy_temp_path ${proxyTemp};`,
      `  fastcgi_temp_path ${fastcgiTemp};`,
      `  uwsgi_temp_path ${uwsgiTemp};`,
      `  scgi_temp_path ${scgiTemp};`,
      privateBlock,
      activityBlock,
      "}",
    ].join("\n");

    // eslint-disable-next-line security/detect-non-literal-fs-filename -- temp config created via mkdtempSync
    fs.writeFileSync(confPath, masterConf, "utf8");

    const stderrChunks: string[] = [];
    const stdoutChunks: string[] = [];
    const proc = spawn("nginx", ["-p", tmpDir, "-c", confPath, "-e", errorLogPath], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    proc.stdout?.on("data", (chunk: Buffer) => stdoutChunks.push(chunk.toString("utf8")));
    proc.stderr?.on("data", (chunk: Buffer) => stderrChunks.push(chunk.toString("utf8")));

    const getLogs = () => {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- temp error log created via mkdtempSync
      const errLog = fs.existsSync(errorLogPath) ? fs.readFileSync(errorLogPath, "utf8") : "";

      return [
        `stdout: ${stdoutChunks.join("")}`,
        `stderr: ${stderrChunks.join("")}`,
        `error.log: ${errLog}`,
      ].join("\n");
    };

    try {
      await waitForUrl(`http://127.0.0.1:${privatePort}/version.json`, proc, getLogs);
      await waitForUrl(`http://127.0.0.1:${activityPort}/version.json`, proc, getLogs);

      // 1. Private panel cache headers & SPA entry
      const versionRes = await request.get(`http://127.0.0.1:${privatePort}/version.json`);
      expect(versionRes.status()).toBe(200);
      expect(versionRes.headers()["cache-control"]).toContain("no-store");

      const indexRes = await request.get(`http://127.0.0.1:${privatePort}/index.html`);
      expect(indexRes.status()).toBe(200);
      expect(indexRes.headers()["cache-control"]).toContain("no-store");

      // Unhashed static asset (robots.txt) must revalidate on every use
      const robotsRes = await request.get(`http://127.0.0.1:${privatePort}/robots.txt`);
      expect(robotsRes.status()).toBe(200);
      expect(robotsRes.headers()["cache-control"]).toContain("no-cache");
      expect(robotsRes.headers()["cache-control"]).toContain("must-revalidate");

      // Versioned hashed asset gets immutable long-term cache

      const assets = fs.readdirSync(path.join(distDir, "assets"));
      const jsAsset = assets.find((f) => f.endsWith(".js"));
      expect(jsAsset).toBeTruthy();

      const assetRes = await request.get(`http://127.0.0.1:${privatePort}/assets/${jsAsset}`);
      expect(assetRes.status()).toBe(200);
      expect(assetRes.headers()["cache-control"]).toContain("immutable");

      // Missing hashed asset MUST return 404 with no-store (never immutable!)
      const missingAsset = await request.get(
        `http://127.0.0.1:${privatePort}/assets/nonexistent-chunk-404.js`,
      );
      expect(missingAsset.status()).toBe(404);
      expect(missingAsset.headers()["cache-control"]).toContain("no-store");
      expect(missingAsset.headers()["cache-control"]).not.toContain("immutable");

      // Proxied API responses receive no-store and /api/voice-triggers has no trailing-slash redirect
      const readyRes = await request.get(`http://127.0.0.1:${privatePort}/api/ready`);
      expect(readyRes.status()).toBe(200);
      expect(readyRes.headers()["cache-control"] ?? "").toContain("no-store");

      const vtRes = await request.get(`http://127.0.0.1:${privatePort}/api/voice-triggers`, {
        maxRedirects: 0,
      });
      // Unauthenticated returns 401 directly — must NOT 301/308 redirect!
      expect(vtRes.status()).toBe(401);

      // WebSocket endpoint is proxied through Nginx (unauthenticated returns 401, not 404)
      const wsRes = await request.get(`http://127.0.0.1:${privatePort}/ws`, { maxRedirects: 0 });
      expect(wsRes.status()).toBe(401);

      // 2. Discord Activity listener strict isolation (default-deny + explicit allowlist)
      const actRoot = await request.get(`http://127.0.0.1:${activityPort}/`);
      expect(actRoot.status()).toBe(200);
      expect(actRoot.headers()["cache-control"]).toContain("no-store");
      expect(actRoot.headers()["content-security-policy"]).toContain("https://discord.com");

      const actHtml = await request.get(`http://127.0.0.1:${activityPort}/activity`);
      expect(actHtml.status()).toBe(200);
      expect(actHtml.headers()["cache-control"]).toContain("no-store");

      const actVersion = await request.get(`http://127.0.0.1:${activityPort}/version.json`);
      expect(actVersion.status()).toBe(200);
      expect(actVersion.headers()["cache-control"]).toContain("no-store");

      const actConfig = await request.get(`http://127.0.0.1:${activityPort}/api/activity/config`);
      expect(actConfig.status()).toBe(200);
      expect(actConfig.headers()["cache-control"]).toContain("no-store");

      // Private routes and admin APIs MUST return 404 on the Activity listener
      for (const blockedPath of [
        "/sounds",
        "/api/overview",
        "/api/settings",
        "/api/auth/me",
        "/api/voice-triggers",
        "/ws",
        "/docs",
      ]) {
        const blocked = await request.get(`http://127.0.0.1:${activityPort}${blockedPath}`);
        expect(blocked.status(), `Activity listener must block ${blockedPath} with 404`).toBe(404);
      }
    } finally {
      proc.kill("SIGTERM");
      await new Promise((resolve) => {
        const timer = setTimeout(() => {
          proc.kill("SIGKILL");
          resolve(undefined);
        }, 2_000);
        proc.once("exit", () => {
          clearTimeout(timer);
          resolve(undefined);
        });
      });
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
