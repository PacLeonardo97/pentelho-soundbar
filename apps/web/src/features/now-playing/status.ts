import type { NowPlayingSnapshot } from "../../types/nowPlaying";
import type { LocalPlaybackState } from "./useNowPlayingPlayback";

export interface OverlayInfo {
  kind: "loading" | "error" | "idle";
  label: string;
}

export function resolveStatusSummary(
  snapshot: NowPlayingSnapshot,
  listening: boolean,
  playbackState: LocalPlaybackState,
  playbackMessage: string | null,
): OverlayInfo | null {
  if (!snapshot.transport) {
    return snapshot.state === "connecting" || snapshot.state === "buffering"
      ? { kind: "loading", label: "Preparando transmissão…" }
      : { kind: "idle", label: "Transporte indisponível" };
  }

  if (snapshot.transport.kind === "unsupported") {
    return { kind: "error", label: "Transporte não suportado neste navegador" };
  }

  if (!listening) {
    return { kind: "idle", label: "Reprodução local desativada por você" };
  }

  if (playbackState === "connecting" || playbackState === "buffering") {
    return { kind: "loading", label: playbackMessage ?? "Conectando à transmissão…" };
  }

  if (playbackState === "blocked") {
    return {
      kind: "error",
      label: playbackMessage ?? "Reprodução automática bloqueada. Clique em continuar.",
    };
  }

  if (playbackState === "error") {
    return { kind: "error", label: playbackMessage ?? "Erro na reprodução local." };
  }

  return null;
}
