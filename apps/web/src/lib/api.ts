import { mayMockRequest, mayUseMock } from "./api-policy";

export const DEBUG =
  import.meta.env?.DEV === true && String(import.meta.env?.DEBUG).toLowerCase() === "true";

/** Erro vindo do backend (resposta 4xx). Não cai no mock. */
class BackendError extends Error {}

function isVideoResponseError(path: string, response: Response, isJson: boolean) {
  return path.startsWith("/videos") && !response.ok && isJson;
}

export async function api<T>(
  path: string,
  method = "GET",
  body?: unknown,
  options?: { signal?: AbortSignal },
): Promise<T> {
  const hasJsonBody = body !== undefined && !(body instanceof FormData);
  let status: number | undefined;
  try {
    const r = await fetch("/api" + path, {
      method,
      signal: options?.signal,
      credentials: "include",
      headers: hasJsonBody ? { "Content-Type": "application/json" } : undefined,
      body: body instanceof FormData ? body : hasJsonBody ? JSON.stringify(body) : undefined,
    });
    status = r.status;

    return await readResponse<T>(path, r);
  } catch (cause) {
    if (!DEBUG) throw cause;
    if (
      options?.signal?.aborted ||
      cause instanceof BackendError ||
      !mayUseMock(DEBUG, status) ||
      !mayMockRequest(path, method)
    )
      throw cause;
    console.warn(`[DEBUG] usando mock para ${method} ${path}`);

    const { mockApi } = await import("../mocks/mockApi");
    options?.signal?.throwIfAborted();

    const result = await mockApi<T>(path, method, body);
    options?.signal?.throwIfAborted();

    return stampPlayback(path, result);
  }
}

async function readResponse<T>(path: string, r: Response): Promise<T> {
  const isJson = (r.headers.get("content-type") || "").includes("application/json");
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
