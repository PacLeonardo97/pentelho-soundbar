import type { MediaTarget } from "@soundbot/shared";
import { z } from "zod";

export interface HttpOggOpusTransport {
  kind: "http_ogg_opus";
  streamUrl: string;
  mimeType: string;
  audioCodec: "opus";
  sampleRateHz: number;
  channels: number;
}

export interface HttpWebmTransport {
  kind: "http_webm";
  streamUrl: string;
  mimeType: string;
  audioCodec: "opus";
  videoCodec: "vp8";
}

export interface WebRtcTransport {
  kind: "web_rtc";
  audioCodec: "opus";
  videoCodec: "vp8";
  offerUrl: string;
  answerUrl: string;
  iceUrl: string;
  disconnectUrlTemplate: string;
}

export interface UnsupportedTransport {
  kind: "unsupported";
  rawKind: string;
}

export type NowPlayingTransport =
  HttpOggOpusTransport | HttpWebmTransport | WebRtcTransport | UnsupportedTransport;

export interface WebmServerMetrics {
  videoFrames: number;
  videoKeyframes: number;
  audioFrames: number;
  bytesMuxed: number;
  viewers: number;
  lastVideoMs: number | null;
  lastAudioMs: number | null;
  avSkewMs: number | null;
}

export interface NowPlayingVideoDiagnostics {
  active: boolean;
  sessionId: string | null;
  target: MediaTarget | null;
  transport: string | null;
  state: string;
  resolution: string | null;
  fps: number | null;
  bitrateKbps: number | null;
  viewers: number;
  audioCodec: string | null;
  videoCodec: string | null;
  webm: WebmServerMetrics | null;
}

const httpTransportSchema = z.object({
  kind: z.literal("http_ogg_opus"),
  streamUrl: z.string().min(1),
  mimeType: z.string().min(1),
  audioCodec: z.literal("opus"),
  sampleRateHz: z.number().int().positive(),
  channels: z.number().int().positive(),
});

const httpWebmTransportSchema = z.object({
  kind: z.literal("http_webm"),
  streamUrl: z.string().min(1),
  mimeType: z.string().min(1),
  audioCodec: z.literal("opus"),
  videoCodec: z.literal("vp8"),
});

const webRtcTransportSchema = z.object({
  kind: z.literal("web_rtc"),
  audioCodec: z.literal("opus"),
  videoCodec: z.literal("vp8"),
  offerUrl: z.string().min(1),
  answerUrl: z.string().min(1),
  iceUrl: z.string().min(1),
  disconnectUrlTemplate: z.string().min(1),
});

const snapshotSchema = z.object({
  active: z.boolean(),
  sessionId: z.string().nullable(),
  mediaType: z.string().nullable(),
  target: z.enum(["web", "teamspeak", "discord"]).nullable().optional(),
  state: z.string(),
  title: z.string().nullable(),
  artist: z.string().nullable().optional(),
  album: z.string().nullable().optional(),
  source: z.string().nullable(),
  requestedBy: z.string().nullable(),
  positionMs: z.number().nonnegative().nullable(),
  durationMs: z.number().nonnegative().nullable(),
  hasVideo: z.boolean(),
  listeners: z.number().int().nonnegative(),
  transport: z.unknown(),
  error: z.string().nullable().optional(),
  startedAt: z.string().nullable(),
  updatedAt: z.string(),
});

export type NowPlayingSnapshot = Omit<z.infer<typeof snapshotSchema>, "transport" | "target"> & {
  target?: MediaTarget | null;
  transport: NowPlayingTransport | null;
};

function parseTransport(value: unknown): NowPlayingTransport | null {
  if (value === null) return null;
  if (!value || typeof value !== "object") return { kind: "unsupported", rawKind: "desconhecido" };

  const kind = "kind" in value && typeof value.kind === "string" ? value.kind : "desconhecido";
  if (kind === "http_ogg_opus") return httpTransportSchema.parse(value);
  if (kind === "http_webm") return httpWebmTransportSchema.parse(value);
  if (kind === "web_rtc") return webRtcTransportSchema.parse(value);

  return { kind: "unsupported", rawKind: kind };
}

export function parseNowPlayingSnapshot(value: unknown): NowPlayingSnapshot {
  const snapshot = snapshotSchema.parse(value);

  return {
    ...snapshot,
    target: snapshot.target ?? null,
    transport: parseTransport(snapshot.transport),
  };
}

export function formatMediaTime(valueMs: number | null): string {
  if (valueMs === null || !Number.isFinite(valueMs)) return "--:--";

  const totalSeconds = Math.max(0, Math.floor(valueMs / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = String(totalSeconds % 60).padStart(2, "0");

  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}`
    : `${minutes}:${seconds}`;
}
