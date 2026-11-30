import { openAsBlob } from "node:fs";
import { setTimeout as delay } from "node:timers/promises";

import type { VideoItem, VideoPlaybackStatus } from "@soundbot/shared";

import { SERVER_PORT } from "../../config/constants/server.constants.js";
import { environment } from "../../config/env.js";
import { LocalVideoProvider } from "./providers/local-video-provider.js";

const file = process.argv[2];
if (!file) throw new Error("Uso: npm run video:poc -w @soundbot/server -- /caminho/video.mp4");
await new LocalVideoProvider().inspect(file, "mp4", "video/mp4");

const base = environment.VIDEO_POC_API_URL || `http://127.0.0.1:${SERVER_PORT}`;
const password = environment.ADMIN_PASSWORD;
if (!password) throw new Error("Defina ADMIN_PASSWORD no ambiente da PoC");

const login = await fetch(`${base}/api/auth/login`, {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ username: environment.ADMIN_USERNAME, password }),
});
if (!login.ok) throw new Error(`Login da PoC: HTTP ${login.status}`);

const cookie = login.headers.get("set-cookie")?.split(";")[0];
if (!cookie) throw new Error("Sessão não recebida");
async function request<T>(path: string, method = "GET", body?: FormData | object): Promise<T> {
  const multipart = body instanceof FormData;
  const response = await fetch(base + "/api" + path, {
    method,
    headers: {
      cookie: cookie!,
      ...(!multipart && body ? { "content-type": "application/json" } : {}),
    },
    body: multipart ? body : body ? JSON.stringify(body) : undefined,
  });
  const payload = (await response.json()) as T & { error?: string };
  if (!response.ok) throw new Error(payload.error || `HTTP ${response.status}`);

  return payload;
}

const form = new FormData();
form.set("file", await openAsBlob(file, { type: "video/mp4" }), "PoC.mp4");

const video = await request<VideoItem>("/videos/upload", "POST", form);
await request("/videos/player/play", "POST", { provider: "local", videoId: video.id });
process.stdout.write(
  "Compartilhamento publicado. Abra a transmissão no cliente oficial do TS6 (mesmo canal).\n",
);

const deadline = Date.now() + 120000;
let confirmed = false;
try {
  while (Date.now() < deadline) {
    const status = await request<VideoPlaybackStatus>("/videos/player");
    if (status.state === "ERROR") throw new Error(status.error);
    if (status.state === "PLAYING" && (status.viewers ?? 0) > 0) {
      confirmed = true;
      process.stdout.write(
        "WEBRTC_STREAM_SENDING: espectador conectado e RTP em transmissão. Confirme imagem e som no cliente oficial.\n",
      );
      break;
    }

    await delay(500);
  }

  if (!confirmed) throw new Error("Nenhum espectador recebeu mídia antes do timeout");
} finally {
  if (!confirmed) await request("/videos/player/stop", "POST");
}
