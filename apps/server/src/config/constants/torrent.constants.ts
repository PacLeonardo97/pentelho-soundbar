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
  /** Opportunistic metadata fetch budget during registration before falling back to declared magnet info. */
  opportunisticResolveTimeoutMs: 6_000,
  /** Non-fatal inactivity watchdog trigger during preparation and playback. */
  inactivityWatchdogMs: 15_000,
  /** Bounded backoff delays between automatic swarm recovery attempts. */
  recoveryBackoffMs: [15_000, 30_000, 45_000] as readonly number[],
  metadataTimeoutMs: 120_000,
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

export const TORRENT_DHT = {
  minOperationalNodes: 8,
  minHealthyNodes: 16,
  targetRoutingTableNodes: 64,
  minPersistedForIndependentBoot: 16,
  maxBootstrapPersistedNodes: 32,
  maxRestoreNodes: 64,
  maxPersistedNodes: 512,
  maxNodeAgeDays: 7,
  maxNodeFailures: 3,
  contingencyWaitMs: 4_000,
  refreshIntervalMs: 120_000,
  persistIntervalMs: 120_000,
  recoveryBackoffMs: [1_000, 2_000, 4_000, 8_000, 16_000],
} as const;
