import { create } from "zustand";

import { readVoiceDiagnostic, type VoiceDiagnostic } from "../types/voiceDiagnostic";

type DiagnosticState = {
  latest: { diagnostic: VoiceDiagnostic; fallbackProvider?: string } | null;
  clear: () => void;
};

export const useVoiceDiagnostics = create<DiagnosticState>((set) => ({
  latest: null,
  clear: () => set({ latest: null }),
}));

export function applyVoiceDiagnostic(payload: unknown) {
  if (!payload || typeof payload !== "object") return;

  const record = payload as Record<string, unknown>;
  const diagnostic = readVoiceDiagnostic(record.diagnostic);
  if (!diagnostic) return;
  useVoiceDiagnostics.setState({
    latest: {
      diagnostic,
      fallbackProvider:
        typeof record.fallbackProvider === "string" ? record.fallbackProvider : undefined,
    },
  });
}
