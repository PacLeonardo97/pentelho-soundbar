import type { QueryClient } from "@tanstack/react-query";

import { usePlaybackTimeline } from "../state/playback-timeline";
import { applyPrefetchStatus } from "../state/prefetch-status";
import { applyVoiceDiagnostic } from "../state/voice-diagnostics";
import { applyVoiceModelProgress, useVoiceModelDownloads } from "../state/voice-model-downloads";
import { type NowPlayingSnapshot, parseNowPlayingSnapshot } from "../types/nowPlaying";
import { DEBUG } from "./api";
import { queryKeys } from "./query-keys";
import { applyVideoEvent } from "./video-events";

type EventMessage = { type: string; payload: unknown };

function applyQueueOrPlaybackEvent(
  queryClient: QueryClient,
  type: string,
  payload: unknown,
  refresh: (key: string) => void,
) {
  if (type === "playback.progress") {
    applyMusicProgress(payload);
    applyNowPlayingProgress(queryClient, payload);

    return true;
  }

  if (type === "playback.music_volume.changed" || type === "playback.volume.changed") {
    const isMusic = type === "playback.music_volume.changed";
    const rec =
      payload && typeof payload === "object" ? (payload as Record<string, unknown>) : null;
    const volume = Number(rec ? rec.volume : payload);
    const target = rec && typeof rec.target === "string" ? rec.target : "teamspeak";

    if (Number.isFinite(volume)) {
      queryClient.setQueryData<Record<string, unknown>>(["/playback/status"], (old) => {
        if (!old) return old;

        const mapKey = isMusic ? "musicVolumes" : "soundVolumes";
        const currentMap = (old[mapKey] as Record<string, number> | undefined) ?? {};
        const nextMap = { ...currentMap, [target]: volume };

        return {
          ...old,
          [mapKey]: nextMap,
          ...(target === "teamspeak" ? { [isMusic ? "musicVolume" : "volume"]: volume } : {}),
        };
      });
    }

    return true;
  }

  if (type === "queue.updated") {
    refresh("/queue");

    return true;
  }

  if (type === "playback.queue.updated") {
    refresh("/queue");
    refresh("/history");
    refresh("/overview");

    return true;
  }

  if (type.startsWith("playback.")) {
    refresh("/playback/status");
    if (type === "playback.finished" || type === "playback.error" || type === "playback.started") {
      refresh("/history");
      refresh("/overview");
    }

    return true;
  }

  return false;
}

const prefixRefreshes: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["auto_channel.", ["/auto-channel/status", "/bot/status", "/overview"]],
  ["bot.", ["/bot/status", "/overview"]],
  ["sound.", ["/sounds", "/overview"]],
  ["command.", ["/commands", "/overview"]],
  ["music.playlist.", ["/music/playlists"]],
];

export function applyPlaybackMessage(queryClient: QueryClient, raw: string) {
  let message: EventMessage;
  try {
    message = JSON.parse(raw) as EventMessage;
  } catch {
    return;
  }

  if (!isEvent(message)) return;

  const { type, payload } = message;
  if (type === "prefetch.status") {
    applyPrefetchStatus(payload);

    return;
  }

  const refresh = (key: string) => void queryClient.invalidateQueries({ queryKey: [key] });
  if (type === "settings.updated") {
    refresh("/settings");

    return;
  }

  if (type === "history.updated") {
    refresh("/history");

    return;
  }

  if (type === "diagnostics.tick") {
    refresh("/diagnostics");
    refresh("/diagnostics/history");

    return;
  }

  if (applyNowPlayingEvent(queryClient, type, payload)) return;
  if (type === "video:progress") applyNowPlayingVideoProgress(queryClient, payload);
  if (applyVideoEvent(queryClient, type, payload)) return;
  if (applyQueueOrPlaybackEvent(queryClient, type, payload, refresh)) return;
  if (type === "auto_channel.status") {
    queryClient.setQueryData(["/auto-channel/status"], payload);
    queryClient.setQueryData(["/overview"], (prev: Record<string, unknown> | undefined) =>
      prev ? { ...prev, autoChannel: payload } : prev,
    );

    return;
  }

  if (type === "bot.status") {
    queryClient.setQueryData(["/bot/status"], payload);
    queryClient.setQueryData(["/overview"], (prev: Record<string, unknown> | undefined) =>
      prev ? { ...prev, bot: payload } : prev,
    );

    return;
  }

  if (type === "discord.status") {
    queryClient.setQueryData(["/discord/status"], payload);

    return;
  }

  if (type === "teamspeak.channels.updated") {
    refresh("/teamspeak/channels");
    refresh("/teamspeak/users");

    return;
  }

  if (type === "music.favorites.updated") {
    refresh("/music/favorites");

    return;
  }

  if (applyVoiceTriggerEvent(type, payload, refresh)) return;

  for (const [prefix, keys] of prefixRefreshes) {
    if (type.startsWith(prefix)) {
      for (const key of keys) refresh(key);

      return;
    }
  }
}

function applyVoiceTriggerEvent(type: string, payload: unknown, refresh: (key: string) => void) {
  if (type === "voice_triggers.diagnostic") {
    applyVoiceDiagnostic(payload);

    return true;
  }

  if (type === "voice_triggers.settings.updated") {
    refresh("/voice-triggers/settings");
    refresh("/voice-triggers/status");
    refresh("/voice-triggers/providers");

    return true;
  }

  if (type === "voice_triggers.status.updated") {
    refresh("/voice-triggers/status");

    return true;
  }

  if (type === "voice_triggers.changed") {
    refresh("/voice-triggers");

    return true;
  }

  if (type === "voice_triggers.models.progress") {
    applyVoiceModelProgress(payload);

    return true;
  }

  if (type === "voice_triggers.models.updated") {
    const info = payload as { provider?: unknown; id?: unknown } | null;
    if (info && typeof info.provider === "string" && typeof info.id === "string")
      useVoiceModelDownloads.getState().clear(info.provider, info.id);
    refresh("/voice-triggers/models");
    refresh("/voice-triggers/providers");
    refresh("/voice-triggers/engine/providers");
    refresh("/voice-triggers/status");

    return true;
  }

  if (type === "voice_triggers.executed") {
    refresh("/voice-triggers/history");
    refresh("/voice-triggers/status");
    refresh("/voice-triggers/engine/sessions");
    refresh("/history");

    return true;
  }

  if (type === "voice_engine.providers.updated") {
    refresh("/voice-triggers/engine/providers");
    refresh("/voice-triggers/providers");
    refresh("/voice-triggers/status");

    return true;
  }

  if (type === "voice_engine.session.updated") {
    refresh("/voice-triggers/engine/sessions");

    return true;
  }

  return false;
}

const NOW_PLAYING_EVENTS = new Set([
  "now_playing.snapshot",
  "now_playing.started",
  "now_playing.updated",
  "now_playing.ended",
  "now_playing.error",
]);

function extractNowPlayingSnapshot(type: string, payload: unknown): NowPlayingSnapshot | null {
  const isErrorEnvelope =
    type === "now_playing.error" && payload && typeof payload === "object" && "snapshot" in payload;
  const rawSnapshot = isErrorEnvelope ? (payload as { snapshot: unknown }).snapshot : payload;

  try {
    const parsed = parseNowPlayingSnapshot(rawSnapshot);
    if (
      type === "now_playing.error" &&
      !parsed.error &&
      payload &&
      typeof payload === "object" &&
      "error" in payload &&
      typeof (payload as { error: unknown }).error === "string"
    ) {
      return { ...parsed, error: (payload as { error: string }).error };
    }

    return parsed;
  } catch {
    return null;
  }
}

function isObsoleteNowPlayingSnapshot(
  type: string,
  prev: NowPlayingSnapshot | undefined,
  next: NowPlayingSnapshot,
): boolean {
  // Authoritative resynchronization sent by the server on initial WebSocket connect/reconnect.
  if (type === "now_playing.snapshot") return false;
  if (!prev) return false;

  const prevAt = Date.parse(prev.updatedAt);
  const nextAt = Date.parse(next.updatedAt);
  const hasTimestamps = Number.isFinite(prevAt) && Number.isFinite(nextAt);

  if (hasTimestamps && nextAt < prevAt) return true;

  const isSessionScopedUpdate = type === "now_playing.updated" || type === "now_playing.ended";
  const mismatchedSession = Boolean(
    prev.active && prev.sessionId && next.sessionId && next.sessionId !== prev.sessionId,
  );

  return isSessionScopedUpdate && mismatchedSession && (!hasTimestamps || nextAt <= prevAt);
}

function applyNowPlayingEvent(queryClient: QueryClient, type: string, payload: unknown): boolean {
  if (!NOW_PLAYING_EVENTS.has(type)) return false;
  if (DEBUG) return true;

  const next = extractNowPlayingSnapshot(type, payload);
  if (!next) return true;

  const prev = queryClient.getQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying);
  if (isObsoleteNowPlayingSnapshot(type, prev, next)) return true;

  queryClient.setQueryData(queryKeys.nowPlaying, next);

  return true;
}

function applyNowPlayingProgress(queryClient: QueryClient, payload: unknown) {
  if (DEBUG || !payload || typeof payload !== "object") return;

  const record = payload as { progressMs?: unknown; durationMs?: unknown };
  if (typeof record.progressMs !== "number" || !Number.isFinite(record.progressMs)) return;

  const progressMs = Math.max(0, Math.round(record.progressMs));
  const durationMs =
    typeof record.durationMs === "number" &&
    Number.isFinite(record.durationMs) &&
    record.durationMs > 0
      ? Math.round(record.durationMs)
      : undefined;

  queryClient.setQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying, (prev) => {
    if (!prev || !prev.active || (prev.mediaType !== "music" && prev.mediaType !== "sound")) {
      return prev;
    }

    return {
      ...prev,
      positionMs: progressMs,
      durationMs: durationMs ?? prev.durationMs,
    };
  });
}

function applyNowPlayingVideoProgress(queryClient: QueryClient, payload: unknown) {
  if (DEBUG || !payload || typeof payload !== "object") return;

  const record = payload as { position?: unknown; duration?: unknown };
  if (typeof record.position !== "number" || !Number.isFinite(record.position)) return;

  const positionMs = Math.max(0, Math.round(record.position * 1000));
  const durationMs =
    typeof record.duration === "number" && Number.isFinite(record.duration) && record.duration > 0
      ? Math.round(record.duration * 1000)
      : undefined;

  queryClient.setQueryData<NowPlayingSnapshot>(queryKeys.nowPlaying, (prev) => {
    if (!prev || !prev.active || prev.mediaType !== "video") return prev;

    return {
      ...prev,
      positionMs,
      durationMs: durationMs ?? prev.durationMs,
    };
  });
}

function applyMusicProgress(payload: unknown) {
  const progress = payload as { id: string; progressMs: number };
  if (progress && typeof progress.id === "string" && Number.isFinite(progress.progressMs))
    usePlaybackTimeline.getState().musicTick(progress.id, progress.progressMs);
}

function isEvent(message: unknown): message is EventMessage {
  return Boolean(
    message && typeof message === "object" && "type" in message && typeof message.type === "string",
  );
}
