import { spawn } from "node:child_process";
import { access, mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const workspace = fileURLToPath(new URL("../", import.meta.url));
const fixtures = process.argv[2]
  ? [process.argv[2]]
  : ["torrent-form", "modal-browser", "voice-provider", "kws-models"];
const candidates = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
  "/usr/bin/google-chrome",
].filter(Boolean);

let browserPath;

for (const path of candidates) {
  try {
    await access(path);
    browserPath = path;
    break;
  } catch {
    /* Try the next installed browser. */
  }
}

if (!browserPath) throw new Error("Chrome/Chromium is required for the browser regression test");

const isUnix = process.platform !== "win32";
const isLinux = process.platform === "linux";

async function terminateProcessGroup(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;

  const exited = new Promise((resolve) => {
    child.once("exit", resolve);
  });

  const sendSignal = (sig) => {
    try {
      if (isUnix && child.pid) {
        process.kill(-child.pid, sig);
      } else {
        child.kill(sig);
      }
    } catch {
      /* Process already exited. */
    }
  };

  sendSignal("SIGTERM");

  const graceful = await Promise.race([exited.then(() => true), delay(3000).then(() => false)]);
  if (!graceful) {
    sendSignal("SIGKILL");
    await Promise.race([exited, delay(2000)]);
  }
}

const temporary = await mkdtemp(join(tmpdir(), "soundbot-torrent-browser-"));
const reserve = createServer();
await new Promise((resolve) => reserve.listen(0, "127.0.0.1", resolve));

const port = reserve.address().port;
await new Promise((resolve) => reserve.close(resolve));

const vite = spawn(
  process.execPath,
  [
    fileURLToPath(new URL("../../../node_modules/vite/bin/vite.js", import.meta.url)),
    "--host",
    "127.0.0.1",
    "--port",
    String(port),
  ],
  { cwd: workspace, detached: isUnix, stdio: "ignore" },
);

const chromeArgs = [
  "--headless=new",
  "--remote-debugging-port=0",
  `--user-data-dir=${temporary}`,
  "--no-first-run",
  "--no-default-browser-check",
  "--disable-gpu",
  "--disable-dev-shm-usage",
  "--disable-crash-reporter",
  "--disable-breakpad",
  ...(isLinux ? ["--no-sandbox", "--disable-setuid-sandbox"] : []),
  "about:blank",
];

let chromeStderr = "";
let stderrDebugPort;
const chrome = spawn(browserPath, chromeArgs, {
  detached: isUnix,
  stdio: ["ignore", "ignore", "pipe"],
});

chrome.stderr?.on("data", (chunk) => {
  const text = chunk.toString("utf8");
  chromeStderr += text;

  const match = text.match(/DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)\//);
  if (match) stderrDebugPort = Number(match[1]);
});

let socket;
try {
  let debugPort;

  for (let attempt = 0; attempt < 200; attempt++) {
    if (stderrDebugPort) {
      debugPort = stderrDebugPort;
      break;
    }

    if (chrome.exitCode !== null) {
      throw new Error(
        `Chrome exited prematurely with code ${chrome.exitCode}: ${chromeStderr.trim()}`,
      );
    }

    try {
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Private mkdtemp browser profile created in this test script.
      const activePort = await readFile(join(temporary, "DevToolsActivePort"), "utf8");
      const parsed = Number(activePort.split("\n")[0]);
      if (Number.isFinite(parsed) && parsed > 0) {
        debugPort = parsed;
        break;
      }
    } catch {
      /* Wait for DevToolsActivePort or stderr banner. */
    }

    await delay(100);
  }

  if (!debugPort) {
    throw new Error(`Chrome did not start within timeout. stderr: ${chromeStderr.trim()}`);
  }

  const pages = await (await fetch(`http://127.0.0.1:${debugPort}/json`)).json();
  socket = new WebSocket(pages.find((page) => page.type === "page").webSocketDebuggerUrl);
  await new Promise((resolve) => socket.addEventListener("open", resolve, { once: true }));

  let id = 0;
  const pending = new Map();
  socket.addEventListener("message", (event) => {
    const result = JSON.parse(event.data);
    if (result.id && pending.has(result.id)) {
      const current = pending.get(result.id);
      pending.delete(result.id);
      result.error
        ? current.reject(new Error(JSON.stringify(result.error)))
        : current.resolve(result.result);
    }
  });

  const call = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const key = ++id;
      pending.set(key, { resolve, reject });
      socket.send(JSON.stringify({ id: key, method, params }));
    });

  for (const fixture of fixtures) {
    const globalFn =
      "run" +
      fixture.replace(/(^|[-_])(\w)/g, (_match, _separator, letter) => letter.toUpperCase()) +
      "Checks";
    const pageUrl = `http://127.0.0.1:${port}/tests/${fixture}.html`;

    for (let attempt = 0; attempt < 100; attempt++) {
      try {
        const ready = await fetch(pageUrl);
        if (ready.ok) break;
      } catch {
        /* Wait for Vite. */
      }

      await delay(100);
    }

    await call("Page.navigate", { url: pageUrl });

    let ready = false;

    for (let attempt = 0; attempt < 100; attempt++) {
      const result = await call("Runtime.evaluate", {
        expression: `typeof window.${globalFn} === 'function'`,
        returnByValue: true,
      });
      if (result.result.value) {
        ready = true;
        break;
      }

      await delay(100);
    }

    if (!ready) throw new Error(`Browser fixture did not load: ${fixture}`);

    const result = await call("Runtime.evaluate", {
      expression: `window.${globalFn}()`,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
    process.stdout.write(JSON.stringify({ fixture, ...result.result.value }) + "\n");
  }
} finally {
  socket?.close();
  await Promise.all([terminateProcessGroup(chrome), terminateProcessGroup(vite)]);
  await rm(temporary, { recursive: true, force: true });
}
