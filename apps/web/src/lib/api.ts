import { mockApi } from "../mocks/mockApi";
import { mayUseMock } from "./api-policy";

export const DEBUG = String(import.meta.env.DEBUG).toLowerCase() === "true";

/** Erro vindo do backend (resposta 4xx). Não cai no mock. */
class BackendError extends Error {}

function isVideoResponseError(path: string, response: Response, isJson: boolean) {
  return path.startsWith("/videos") && !response.ok && isJson;
}

export async function api<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  const hasJsonBody = body !== undefined && !(body instanceof FormData);
  let status: number | undefined;
  try {
    const r = await fetch("/api" + path, {
      method,
      credentials: "include",
      headers: hasJsonBody ? { "Content-Type": "application/json" } : undefined,
      body: body instanceof FormData ? body : hasJsonBody ? JSON.stringify(body) : undefined,
    });
    status = r.status;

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

    return r.json();
  } catch (cause) {
    if (cause instanceof BackendError || !mayUseMock(DEBUG, status)) throw cause;
    console.warn(`[DEBUG] usando mock para ${method} ${path}`);

    return mockApi<T>(path, method, body);
  }
}
