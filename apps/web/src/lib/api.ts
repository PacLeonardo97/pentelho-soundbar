import type { ApiMethod, ApiPath, ApiRequestBody, ApiResponse } from "@soundbot/shared";

import { readVoiceDiagnostic, type VoiceDiagnostic } from "../types/voiceDiagnostic";
import { isDebugMode } from "./api-policy";

export const DEBUG = isDebugMode(import.meta.env?.DEBUG, import.meta.env?.DEV === true);

/** Erro vindo do backend (resposta 4xx). Não cai no mock. */
export class BackendError extends Error {
  constructor(
    message: string,
    public readonly diagnostic?: VoiceDiagnostic,
  ) {
    super(message);
    this.name = "BackendError";
  }
}

function isVideoResponseError(path: string, response: Response, isJson: boolean) {
  return path.startsWith("/videos") && !response.ok && isJson;
}

export async function api<T>(
  path: string,
  method = "GET",
  body?: unknown,
  options?: { signal?: AbortSignal },
): Promise<T> {
  if (DEBUG) {
    options?.signal?.throwIfAborted();

    const { mockApi } = await import("../mocks/mockApi");
    options?.signal?.throwIfAborted();

    const result = await mockApi<T>(path, method, body);
    options?.signal?.throwIfAborted();

    return stampPlayback(path, result);
  }

  const hasJsonBody = body !== undefined && !(body instanceof FormData);
  const response = await fetch("/api" + path, {
    method,
    signal: options?.signal,
    credentials: "include",
    headers: hasJsonBody ? { "Content-Type": "application/json" } : undefined,
    body: body instanceof FormData ? body : hasJsonBody ? JSON.stringify(body) : undefined,
  });

  return readResponse<T>(path, response);
}

/**
 * Strongly-typed OpenAPI client wrapper preserving credentials, AbortSignal,
 * BackendError/VoiceDiagnostic handling, and DEBUG mock fallback.
 */
export function typedApi<P extends ApiPath, M extends ApiMethod = "get">(
  path: P,
  method?: M,
  body?: ApiRequestBody<P, M>,
  options?: { signal?: AbortSignal },
): Promise<ApiResponse<P, M>> {
  const relativePath = path.startsWith("/api") ? path.slice(4) : path;

  return api<ApiResponse<P, M>>(relativePath, (method ?? "get").toUpperCase(), body, options);
}

async function readResponse<T>(path: string, r: Response): Promise<T> {
  const isJson = (r.headers.get("content-type") || "").includes("application/json");
  if (!r.ok && isJson && path.startsWith("/voice-triggers")) {
    const payload: unknown = await r.json();
    const record =
      payload && typeof payload === "object" ? (payload as Record<string, unknown>) : {};
    const diagnostic = readVoiceDiagnostic(record.diagnostic);
    throw new BackendError(
      diagnostic?.message || (typeof record.error === "string" ? record.error : `HTTP ${r.status}`),
      diagnostic,
    );
  }

  if (r.status >= 400 && r.status < 500) {
    const message = isJson ? (await r.json()).error : `HTTP ${r.status}`;
    throw new BackendError(message || `HTTP ${r.status}`);
  }

  // A video API error is a real feature response, not permission to simulate playback.
  if (isVideoResponseError(path, r, isJson)) {
    const payload = (await r.json()) as { error?: string };
    throw new BackendError(payload.error || `HTTP ${r.status}`);
  }

  // 5xx ou resposta que não é JSON = backend indisponível (ex.: proxy sem servidor).
  if (r.status >= 500 || !isJson) throw new Error(`Backend indisponível (HTTP ${r.status})`);
  if (!r.ok) throw new BackendError((await r.json()).error || `HTTP ${r.status}`);

  const result = (await r.json()) as T;

  return stampPlayback(path, result);
}

function stampPlayback<T>(path: string, result: T): T {
  return path === "/playback/status" && result && typeof result === "object"
    ? { ...result, receivedAt: Date.now() }
    : result;
}
