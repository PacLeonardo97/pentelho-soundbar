import { api } from "../../lib/api";
import type {
  DiagnosticsHistoryResponse,
  DiagnosticsLogsFilter,
  DiagnosticsLogsResponse,
  DiagnosticsSnapshot,
} from "../../types/diagnostics";

export const diagnosticsKeys = {
  snapshot: ["/diagnostics"] as const,
  history: ["/diagnostics/history"] as const,
  logs: (filters: DiagnosticsLogsFilter) => ["/diagnostics/logs", filters] as const,
};

export function fetchDiagnosticsSnapshot(signal?: AbortSignal) {
  return api<DiagnosticsSnapshot>("/diagnostics", "GET", undefined, { signal });
}

export function fetchDiagnosticsHistory(limit = 120, signal?: AbortSignal) {
  return api<DiagnosticsHistoryResponse>(`/diagnostics/history?limit=${limit}`, "GET", undefined, {
    signal,
  });
}

export function fetchDiagnosticsLogs(filters: DiagnosticsLogsFilter, signal?: AbortSignal) {
  const params = new URLSearchParams();
  if (filters.level && filters.level !== "ALL") params.set("level", filters.level);
  if (filters.category && filters.category !== "ALL") params.set("category", filters.category);
  if (filters.q?.trim()) params.set("q", filters.q.trim());
  if (filters.limit) params.set("limit", String(filters.limit));

  const qs = params.toString();

  return api<DiagnosticsLogsResponse>(`/diagnostics/logs${qs ? `?${qs}` : ""}`, "GET", undefined, {
    signal,
  });
}

export async function downloadSanitizedDiagnostics() {
  const res = await fetch("/api/diagnostics/export", { credentials: "include" });
  if (!res.ok) {
    throw new Error(`Falha ao exportar diagnóstico (HTTP ${res.status})`);
  }

  const blob = await res.blob();
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `soundbot-diagnostics-${new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-")}.json`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}
