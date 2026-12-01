import { tmpdir } from "node:os";
import { join } from "node:path";

export const TORRENT_LIMITS = {
  root: join(tmpdir(), "soundbot", "torrents"),
  cacheBytes: 256 * 1024 ** 2,
  diskBytes: 0,
  windowBytes: 64 * 1024 ** 2,
  initialSeconds: 20,
  aheadSeconds: 90,
  maxPeers: 50,
  downloadBytesPerSecond: 16 * 1024 ** 2,
  uploadBytesPerSecond: 512 * 1024,
  metadataTimeoutMs: 60_000,
  stalledTimeoutMs: 120_000,
  metadataBytes: 8 * 1024 ** 2,
  maxFiles: 1000,
  maxPieces: 262_144,
  maxPieceBytes: 32 * 1024 ** 2,
  metricsIntervalMs: 1000,
  maxHttpReaders: 3,
  resolutionTtlMs: 10 * 60_000,
  maxResolutions: 16,
} as const;
