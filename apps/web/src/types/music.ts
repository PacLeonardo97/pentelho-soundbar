import type { MediaTarget } from "@soundbot/shared";

export type MusicTrack = {
  id?: number;
  provider: "youtube" | "youtube_music" | "spotify";
  providerId: string;
  title: string;
  artist: string;
  album: string | null;
  durationMs: number | null;
  thumbnail: string | null;
  url: string;
  playable: boolean;
};

export type Playlist = { id: number; name: string };
export type QueueItem = {
  id: string;
  soundId: number;
  musicId?: number;
  title: string;
};
export type PlaybackStatus = {
  receivedAt?: number;
  current: QueueItem | null;
  progressMs: number;
  volume?: number;
  musicVolume: number;
  soundVolumes?: Record<MediaTarget, number>;
  musicVolumes?: Record<MediaTarget, number>;
  paused: boolean;
  repeat: "off" | "one" | "all";
};

export function formatDuration(milliseconds: number | null | undefined) {
  if (milliseconds === null || milliseconds === undefined) return "Duração desconhecida";

  const seconds = Math.floor(milliseconds / 1000);

  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}
