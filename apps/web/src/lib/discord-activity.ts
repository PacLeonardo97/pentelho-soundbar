/**
 * Hardened Discord Embedded App SDK RPC bridge and scoped Activity API client.
 *
 * Security properties:
 * - Operates exclusively against `/api/activity/*` (or `/.proxy/api/activity/*` inside
 *   Discord's official `*.discordsays.com` iframe proxy).
 * - Validates `event.source === window.parent` and an explicit HTTPS Discord origin
 *   allowlist on every `postMessage` frame, pinning the verified parent origin after handshake.
 * - Sends viewer tokens ONLY in the `Authorization: Bearer` header (never in URL query params).
 * - Supports background token rotation (`refresh`) for streams longer than 15 minutes and
 *   explicit revocation (`revoke`) on page teardown.
 *
 * Note: `@discord/embedded-app-sdk@2.5.0` was audited and intentionally not added because it
 * depends on a nested vulnerable `zod <4.6.6` (GHSA-mrhx-c7xc-m3w5, high severity, no fix).
 */

export interface DiscordActivityContext {
  frameId: string;
  instanceId: string;
  guildId: string;
  channelId: string;
  platform: string;
}

export interface ActivityConfig {
  enabled: boolean;
  clientId?: string;
}

export interface ActivityAuthSession {
  accessToken: string;
  viewerToken: string;
  expiresIn: number;
  user: { id: string; username: string };
  scope: { guildId: string; channelId: string; instanceId: string };
}

export interface ActivityRefreshResponse {
  viewerToken: string;
  expiresIn: number;
}

import type { WebmServerMetrics } from "../types/nowPlaying";

export interface ActivitySessionSnapshot {
  active: boolean;
  sessionId?: string;
  title?: string;
  state: string;
  position: number;
  duration?: number | null;
  resolution: string;
  fps: number;
  bitrateKbps?: number;
  viewers: number;
  streamUrl?: string;
  serverMetrics?: WebmServerMetrics | null;
}

const RPC_OP_HANDSHAKE = 0;
const RPC_OP_FRAME = 1;

const EXACT_DISCORD_ORIGINS = new Set([
  "https://discord.com",
  "https://ptb.discord.com",
  "https://canary.discord.com",
  "https://discordapp.com",
]);

export function isTrustedDiscordOrigin(origin: string): boolean {
  if (!origin) return false;

  if (EXACT_DISCORD_ORIGINS.has(origin)) return true;

  try {
    const parsed = new URL(origin);
    if (parsed.protocol !== "https:") return false;

    const host = parsed.hostname.toLowerCase();

    return host.endsWith(".discord.com") || host.endsWith(".discordsays.com");
  } catch {
    return false;
  }
}

export function activityApiPrefix(hostname = window.location.hostname): string {
  return hostname.endsWith(".discordsays.com") ? "/.proxy/api/activity" : "/api/activity";
}

export function parseDiscordActivityContext(
  search = window.location.search,
): DiscordActivityContext | null {
  const params = new URLSearchParams(search);
  const frameId = params.get("frame_id")?.trim() ?? "";
  const instanceId = params.get("instance_id")?.trim() ?? "";
  const guildId = params.get("guild_id")?.trim() ?? "";
  const channelId = params.get("channel_id")?.trim() ?? "";
  const platform = params.get("platform")?.trim() ?? "desktop";

  if (!frameId || !instanceId || !guildId || !channelId) {
    return null;
  }

  return { frameId, instanceId, guildId, channelId, platform };
}

export async function fetchActivityConfig(signal?: AbortSignal): Promise<ActivityConfig> {
  const res = await fetch(`${activityApiPrefix()}/config`, { signal, cache: "no-store" });
  if (!res.ok) {
    throw new Error(`Falha ao consultar configuração da Activity (${res.status}).`);
  }

  return (await res.json()) as ActivityConfig;
}

export async function exchangeActivityCode(
  code: string,
  ctx: DiscordActivityContext,
  signal?: AbortSignal,
): Promise<ActivityAuthSession> {
  const res = await fetch(`${activityApiPrefix()}/token`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      code,
      guildId: ctx.guildId,
      channelId: ctx.channelId,
      instanceId: ctx.instanceId,
    }),
    signal,
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `Falha na autenticação OAuth2 da Activity (${res.status}).`);
  }

  return (await res.json()) as ActivityAuthSession;
}

export async function refreshActivityToken(
  viewerToken: string,
  signal?: AbortSignal,
): Promise<ActivityRefreshResponse> {
  const res = await fetch(`${activityApiPrefix()}/refresh`, {
    method: "POST",
    headers: { Authorization: `Bearer ${viewerToken}` },
    signal,
    cache: "no-store",
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `Falha ao renovar sessão da Activity (${res.status}).`);
  }

  return (await res.json()) as ActivityRefreshResponse;
}

export async function revokeActivityToken(viewerToken: string): Promise<void> {
  try {
    await fetch(`${activityApiPrefix()}/revoke`, {
      method: "POST",
      headers: { Authorization: `Bearer ${viewerToken}` },
      keepalive: true,
    });
  } catch {
    // Best-effort revocation on unload.
  }
}

export async function fetchActivitySession(
  viewerToken: string,
  signal?: AbortSignal,
): Promise<ActivitySessionSnapshot> {
  const res = await fetch(`${activityApiPrefix()}/session`, {
    headers: { Authorization: `Bearer ${viewerToken}` },
    signal,
    cache: "no-store",
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as { error?: string } | null;
    throw new Error(body?.error ?? `Falha ao obter sessão da Activity (${res.status}).`);
  }

  return (await res.json()) as ActivitySessionSnapshot;
}

export function activityStreamUrl(): string {
  return `${activityApiPrefix()}/stream`;
}

interface RpcEnvelope {
  cmd?: string;
  evt?: string;
  nonce?: string;
  data?: {
    code?: string;
    message?: string;
  };
}

function isTrustedParentFrameEvent(event: MessageEvent, pinnedOrigin?: string): boolean {
  if (event.source !== window.parent) return false;

  if (!isTrustedDiscordOrigin(event.origin)) return false;

  if (pinnedOrigin && event.origin !== pinnedOrigin) return false;

  return Array.isArray(event.data) && event.data.length >= 2;
}

function resolveInitialHandshakeOrigin(): string {
  try {
    if (document.referrer) {
      const refOrigin = new URL(document.referrer).origin;
      if (isTrustedDiscordOrigin(refOrigin)) return refOrigin;
    }
  } catch {
    // Fallback to Discord primary origin if referrer is stripped.
  }

  return "https://discord.com";
}

/**
 * Executes the official Discord Embedded App SDK iframe RPC handshake, OAuth2
 * `AUTHORIZE` code grant, server-side token exchange, and `AUTHENTICATE` call.
 */
export async function authenticateDiscordActivity(
  clientId: string,
  ctx: DiscordActivityContext,
): Promise<ActivityAuthSession> {
  if (window.parent === window) {
    throw new Error("A Activity precisa ser aberta dentro de um canal de voz do Discord.");
  }

  const parentOrigin = await sendDiscordHandshake(clientId, ctx.frameId);
  const code = await requestDiscordAuthorizeCode(clientId, parentOrigin);
  const session = await exchangeActivityCode(code, ctx);
  await completeDiscordAuthenticate(session.accessToken, parentOrigin);

  return session;
}

function sendDiscordHandshake(clientId: string, frameId: string): Promise<string> {
  const initialTarget = resolveInitialHandshakeOrigin();

  return new Promise((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      window.removeEventListener("message", onMessage);
      reject(new Error("Tempo esgotado aguardando handshake da Discord Activity."));
    }, 10_000);

    function onMessage(event: MessageEvent) {
      if (!isTrustedParentFrameEvent(event)) return;

      const [opcode, payload] = event.data as [number, RpcEnvelope];
      if (opcode === RPC_OP_FRAME && payload?.cmd === "DISPATCH" && payload?.evt === "READY") {
        window.clearTimeout(timeout);
        window.removeEventListener("message", onMessage);
        resolve(event.origin);
      }
    }

    window.addEventListener("message", onMessage);
    window.parent.postMessage(
      [RPC_OP_HANDSHAKE, { v: 1, encoding: "json", client_id: clientId, frame_id: frameId }],
      initialTarget,
    );
  });
}

function requestDiscordAuthorizeCode(clientId: string, parentOrigin: string): Promise<string> {
  const nonce = crypto.randomUUID();

  return new Promise((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      window.removeEventListener("message", onMessage);
      reject(new Error("Tempo esgotado aguardando autorização OAuth2 do Discord."));
    }, 15_000);

    function onMessage(event: MessageEvent) {
      if (!isTrustedParentFrameEvent(event, parentOrigin)) return;

      const [opcode, payload] = event.data as [number, RpcEnvelope];
      if (opcode !== RPC_OP_FRAME || payload?.nonce !== nonce) return;

      window.clearTimeout(timeout);
      window.removeEventListener("message", onMessage);
      if (payload.evt === "ERROR") {
        reject(new Error(payload.data?.message ?? "Autorização OAuth2 recusada no Discord."));

        return;
      }

      const code = payload.data?.code;
      if (!code) {
        reject(new Error("Discord não retornou código OAuth2."));

        return;
      }

      resolve(code);
    }

    window.addEventListener("message", onMessage);
    window.parent.postMessage(
      [
        RPC_OP_FRAME,
        {
          cmd: "AUTHORIZE",
          args: {
            client_id: clientId,
            response_type: "code",
            state: nonce,
            prompt: "none",
            scope: ["identify"],
          },
          nonce,
        },
      ],
      parentOrigin,
    );
  });
}

function completeDiscordAuthenticate(accessToken: string, parentOrigin: string): Promise<void> {
  const nonce = crypto.randomUUID();

  return new Promise((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      window.removeEventListener("message", onMessage);
      reject(new Error("Tempo esgotado confirmando autenticação na Discord Activity."));
    }, 10_000);

    function onMessage(event: MessageEvent) {
      if (!isTrustedParentFrameEvent(event, parentOrigin)) return;

      const [opcode, payload] = event.data as [number, RpcEnvelope];
      if (opcode !== RPC_OP_FRAME || payload?.nonce !== nonce) return;

      window.clearTimeout(timeout);
      window.removeEventListener("message", onMessage);
      if (payload.evt === "ERROR") {
        reject(new Error(payload.data?.message ?? "Falha ao autenticar sessão no Discord."));

        return;
      }

      resolve();
    }

    window.addEventListener("message", onMessage);
    window.parent.postMessage(
      [
        RPC_OP_FRAME,
        {
          cmd: "AUTHENTICATE",
          args: { access_token: accessToken },
          nonce,
        },
      ],
      parentOrigin,
    );
  });
}
