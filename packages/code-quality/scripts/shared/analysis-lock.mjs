import { createHash } from "node:crypto";
import { realpathSync } from "node:fs";
import { createServer } from "node:net";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import { writeOutput } from "./cli-output.mjs";

// eslint-disable-next-line security/detect-non-literal-fs-filename -- Canonicalize the repository root.
const ROOT = realpathSync(fileURLToPath(new URL("../../../../", import.meta.url)));

const HOST = "127.0.0.1";
const RETRY_MS = 2_000;
const HEARTBEAT_MS = 10_000;
const TIMEOUT_MS = 30 * 60_000;

const hash = createHash("sha256").update(ROOT).digest();

const PORT = 49152 + (hash.readUInt32BE(0) % 16384);

function log(message) {
  writeOutput(`[Analysis Lock] ${message}`);
}

function tryAcquire() {
  return new Promise((resolve, reject) => {
    const server = createServer((socket) => {
      socket.destroy();
    });

    server.once("error", (error) => {
      if (error.code === "EADDRINUSE") {
        resolve(null);

        return;
      }

      reject(error);
    });

    server.listen(
      {
        host: HOST,
        port: PORT,
        exclusive: true,
      },
      () => {
        resolve(server);
      },
    );
  });
}

export async function acquireAnalysisLock({ isStopping = () => false } = {}) {
  const started = Date.now();

  let lastHeartbeat = 0;
  let waiting = false;

  while (!isStopping()) {
    const server = await tryAcquire();

    if (server) {
      if (isStopping()) {
        await new Promise((resolve) => {
          server.close(resolve);
        });

        return null;
      }

      log("Exclusive analysis lock acquired.");

      let released = false;

      return async function release() {
        if (released) return;

        released = true;

        await new Promise((resolve) => {
          server.close(resolve);
        });

        log("Exclusive analysis lock released.");
      };
    }

    const now = Date.now();
    const elapsed = now - started;

    if (elapsed >= TIMEOUT_MS) {
      throw new Error("Timed out waiting for the analysis lock.");
    }

    if (!waiting) {
      waiting = true;

      log("Another analysis or local port owner is active.");
      log("Waiting for exclusive access...");
    }

    if (now - lastHeartbeat >= HEARTBEAT_MS) {
      lastHeartbeat = now;

      log(`Still waiting (${Math.floor(elapsed / 1000)}s).`);
    }

    await delay(RETRY_MS);
  }

  return null;
}
