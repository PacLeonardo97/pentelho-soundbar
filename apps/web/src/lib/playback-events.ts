import type { QueryClient } from "@tanstack/react-query";

import { usePlaybackTimeline } from "../state/playback-timeline";
import { applyPrefetchStatus } from "../state/prefetch-status";
import { applyVoiceDiagnostic } from "../state/voice-diagnostics";
import { applyVoiceModelProgress, useVoiceModelDownloads } from "../state/voice-model-downloads";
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

    return true;
  }

  if (type === "playback.music_volume.changed") {
    queryClient.setQueryData<{ musicVolume: number }>(["/playback/status"], (old) =>
      old ? { ...old, musicVolume: Number(payload) } : old,
    );

    return true;
  }

  if (type === "queue.updated") {
    refresh("/queue");
    refresh("/playback/queue");
    refresh("/videos/queue");

    return true;
  }

  if (type === "playback.queue.updated") {
    refresh("/queue");
    refresh("/playback/queue");
    refresh("/history");

    return true;
  }

  if (type.startsWith("playback.")) {
    refresh("/playback/status");
    if (type === "playback.finished" || type === "playback.error" || type === "playback.started") {
      refresh("/history");
      refresh("/music/history");
    }

    return true;
  }

  return false;
}

const prefixRefreshes: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["auto_channel.", ["/auto-channel/status", "/bot/status"]],
  ["bot.", ["/bot/status"]],
  ["sound.", ["/sounds"]],
  ["command.", ["/commands"]],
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

  if (applyVideoEvent(queryClient, type, payload)) return;
  if (applyQueueOrPlaybackEvent(queryClient, type, payload, refresh)) return;
  if (type === "auto_channel.status") {
    queryClient.setQueryData(["/auto-channel/status"], payload);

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
