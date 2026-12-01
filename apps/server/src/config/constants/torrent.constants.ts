import { tmpdir } from "node:os";
import { join } from "node:path";

export const TORRENT_LIMITS = {
  root: join(tmpdir(), "soundbot", "torrents"),
  cacheBytes: 512 * 1024 ** 2,
  diskBytes: 0,
  windowBytes: 128 * 1024 ** 2,
  initialSeconds: 20,
  aheadSeconds: 120,
  maxPeers: 200,
  /** -1 disables WebTorrent ThrottleGroup for full-speed download & tit-for-tat reciprocation. */
  downloadBytesPerSecond: -1,
  uploadBytesPerSecond: -1,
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
