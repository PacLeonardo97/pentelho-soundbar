import { randomBytes, randomUUID } from "node:crypto";
import { once } from "node:events";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

import type { TorrentMetrics, TorrentSwarmState } from "@soundbot/shared";
import type { TorrentFile } from "webtorrent";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { type BoundedChunkStore } from "./chunk-store.js";
import { type Client, destroyClient, type Torrent } from "./sdk.js";
import { torrentError } from "./security.js";

export type Range = { start: number; end: number };
export function parseRange(header: string | undefined, length: number): Range | null {
  if (!header) return { start: 0, end: length - 1 };

  const match = /^bytes=(\d*)-(\d*)$/.exec(header);
  if (!match || (!match[1] && !match[2])) return null;

  const start = match[1] ? Number(match[1]) : Math.max(0, length - Number(match[2]));
  const end = match[1] ? (match[2] ? Number(match[2]) : length - 1) : length - 1;

  return Number.isSafeInteger(start) &&
    Number.isSafeInteger(end) &&
    start >= 0 &&
    start < length &&
    end >= start
    ? { start, end: Math.min(end, length - 1) }
    : null;
}

const HTTP_WRITE_SLICE_BYTES = 64 * 1024;

type RecoverableDiscovery = {
  dhtAnnounce?: () => void;
  tracker?: { update?: () => void };
};

type RecoverableDht = {
  lookup?: (infoHash: Buffer | string, cb?: () => void) => void;
};

/** Trigger non-fatal swarm recovery supported by WebTorrent without destroying the torrent or client. */
export function triggerSwarmRecovery(client: Client, torrent: Torrent): void {
  if (torrent.destroyed || client.destroyed) return;

  const discovery = Reflect.get(torrent, "discovery") as RecoverableDiscovery | undefined;
  try {
    discovery?.dhtAnnounce?.();
  } catch {
    /* Individual DHT re-announce error is non-fatal. */
  }

  try {
    discovery?.tracker?.update?.();
  } catch {
    /* Individual tracker re-announce error is non-fatal. */
  }

  const dht = Reflect.get(client, "dht") as RecoverableDht | undefined;
  if (dht?.lookup && torrent.infoHash) {
    try {
      dht.lookup(torrent.infoHash);
      dht.lookup(randomBytes(20));
    } catch {
      /* Non-fatal DHT lookup error during recovery. */
    }
  }
}

export class TorrentSession {
  readonly abort = new AbortController();
  private readonly windows = new Map<string, { start: number; end: number }>();
  private readonly seenPeers = new Set<string>();
  private readonly server = createServer((req, res) => {
    void this.request(req, res).catch(() => {
      if (!res.headersSent) res.writeHead(503);
      res.end();
    });
  });
  private readonly token = randomUUID();
  private readers = 0;
  private closed = false;
  private paused = false;
  private duration: number | null = null;
  private lastProgress = Date.now();
  private waitingSince: number | null = null;
  private waitingPieceIndex: number | null = null;
  private recovering = false;
  private temporarilyUnavailable = false;
  private recoveryAttempts = 0;
  private lastRecoveryAt = 0;
  private interval?: ReturnType<typeof setInterval>;
  url = "";
  waiting = false;
  constructor(
    readonly client: Client,
    readonly torrent: Torrent,
    readonly cache: BoundedChunkStore,
    readonly file: TorrentFile,
    private readonly limits: {
      windowBytes: number;
      initialSeconds: number;
      aheadSeconds: number;
      stalledTimeoutMs: number;
      inactivityWatchdogMs?: number;
      recoveryBackoffMs?: readonly number[];
    } = TORRENT_LIMITS,
    private readonly registration?: { bytes: number; close: () => Promise<void> },
    private readonly releaseClient?: () => Promise<void>,
    readonly resolvedFile?: { index: number; name: string; path: string; sizeBytes: number },
  ) {
    const markUsefulProgress = () => {
      this.lastProgress = Date.now();
      this.recovering = false;
      this.temporarilyUnavailable = false;
      this.recoveryAttempts = 0;
    };

    torrent.on("download", (bytes: unknown) => {
      if (typeof bytes !== "number" || bytes > 0) markUsefulProgress();
    });
    torrent.on("wire", () => {
      markUsefulProgress();
    });
    torrent.on("peer", (peer: unknown) => {
      if (typeof peer === "string" && !this.seenPeers.has(peer)) {
        this.seenPeers.add(peer);
        markUsefulProgress();
      }
    });
  }
  setPaused(paused: boolean) {
    this.paused = paused;
    if (!paused) this.lastProgress = Date.now();
  }
  async listen() {
    await new Promise<void>((resolve, reject) => {
      this.server.once("error", reject);
      this.server.listen(0, "127.0.0.1", resolve);
    });

    const address = this.server.address();
    if (!address || typeof address === "string") throw new Error("HTTP local indisponível");
    this.url = `http://127.0.0.1:${address.port}/${this.token}`;

    return this;
  }
  setDuration(duration: number) {
    this.duration = duration;
  }
  private updateWindow(id: string, position: number, bytes = this.limits.windowBytes) {
    const first = Math.floor(this.file.offset / this.torrent.pieceLength);
    const last = Math.floor((this.file.offset + this.file.length - 1) / this.torrent.pieceLength);
    const start = Math.max(
      first,
      Math.floor((this.file.offset + position) / this.torrent.pieceLength),
    );
    const end = Math.min(
      last,
      start + Math.max(0, Math.ceil(bytes / this.torrent.pieceLength) - 1),
    );
    const previous = this.windows.get(id);
    if (previous?.start === start && previous.end === end) return start;
    this.windows.set(id, { start, end });
    this.reselect();

    return start;
  }
  private reselect() {
    if (this.torrent.destroyed) return;
    this.torrent.deselect(0, this.torrent.pieces.length - 1);

    for (const window of this.windows.values()) this.torrent.select(window.start, window.end, 10);
  }
  private release(id: string) {
    if (!this.windows.delete(id)) return;
    this.reselect();
  }
  private async piece(index: number, signal: AbortSignal) {
    let deadline = Date.now() + this.limits.stalledTimeoutMs;
    let prioritized = false;

    while (!this.cache.has(index)) {
      signal.throwIfAborted();
      this.abort.signal.throwIfAborted();
      if (this.torrent.destroyed) throw torrentError("Sessão torrent encerrada", 409);

      if (this.paused) {
        // Paused playback must never be treated as a network stall or inactivity failure.
        deadline = Date.now() + this.limits.stalledTimeoutMs;
      } else if (Date.now() > deadline) {
        throw torrentError(
          this.torrent.numPeers
            ? "Buffer insuficiente: sem progresso no torrent"
            : "Nenhum peer disponibilizou o arquivo",
          504,
        );
      }

      this.waiting = true;
      this.waitingSince ??= Date.now();
      this.waitingPieceIndex = index;
      // Mark the missing piece critical once per wait instead of churning all peer selections every 100 ms.
      if (!prioritized) {
        this.torrent.critical(index, index);
        prioritized = true;
      }

      this.checkInactivityRecovery(index);

      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(done, 100);
        const onDownload = () => {
          if (this.cache.has(index)) done();
        };

        const abort = () => {
          cleanup();
          reject(new DOMException("Reprodução cancelada", "AbortError"));
        };

        function cleanup() {
          clearTimeout(timer);
          signal.removeEventListener("abort", abort);
          torrent.removeListener("download", onDownload);
        }

        function done() {
          cleanup();
          resolve();
        }

        const torrent = this.torrent;
        torrent.on("download", onDownload);
        signal.addEventListener("abort", abort, { once: true });
      });
    }

    this.waiting = false;
    this.waitingSince = null;
    this.waitingPieceIndex = null;
    this.recovering = false;
    this.temporarilyUnavailable = false;
    this.recoveryAttempts = 0;

    return new Promise<Buffer>((resolve, reject) =>
      this.torrent.store.get(index, {}, (error, data) =>
        error || !data ? reject(error ?? new Error("Chunk indisponível")) : resolve(data),
      ),
    );
  }
  private checkInactivityRecovery(pieceIndex?: number) {
    if (!this.waiting || this.paused || this.torrent.destroyed) return;

    const now = Date.now();
    const watchdogMs = this.limits.inactivityWatchdogMs ?? TORRENT_LIMITS.inactivityWatchdogMs;
    const reference = Math.max(this.lastProgress, this.waitingSince ?? this.lastProgress);
    if (now - reference < watchdogMs) return;

    const backoffs = this.limits.recoveryBackoffMs ?? TORRENT_LIMITS.recoveryBackoffMs;
    const nextBackoff =
      backoffs[Math.min(this.recoveryAttempts, Math.max(0, backoffs.length - 1))] ?? watchdogMs;
    if (this.lastRecoveryAt > 0 && now - this.lastRecoveryAt < nextBackoff) return;

    this.lastRecoveryAt = now;
    this.recoveryAttempts++;
    this.recovering = true;
    if (this.recoveryAttempts >= 2) this.temporarilyUnavailable = true;

    const targetPiece = pieceIndex ?? this.waitingPieceIndex;
    if (targetPiece !== null && !this.torrent.destroyed)
      this.torrent.critical(targetPiece, targetPiece);
    triggerSwarmRecovery(this.client, this.torrent);
  }
  async warm() {
    const wanted = Math.min(
      this.file.length,
      Math.floor(this.limits.windowBytes / 2),
      this.duration
        ? Math.ceil((this.file.length / this.duration) * this.limits.initialSeconds)
        : 1024 ** 2,
    );
    const id = "warm";
    const first = this.updateWindow(id, 0, wanted);
    try {
      for (
        let index = first;
        index <= Math.floor((this.file.offset + wanted - 1) / this.torrent.pieceLength);
        index++
      )
        await this.piece(index, this.abort.signal);
    } finally {
      this.release(id);
    }
  }
  private async request(req: IncomingMessage, res: ServerResponse) {
    if (req.url !== `/${this.token}` || !["GET", "HEAD"].includes(req.method ?? "")) {
      res.writeHead(404);
      res.end();

      return;
    }

    const range = parseRange(req.headers.range, this.file.length);
    if (!range) {
      res.writeHead(416, { "Content-Range": `bytes */${this.file.length}` });
      res.end();

      return;
    }

    if (this.readers >= TORRENT_LIMITS.maxHttpReaders) {
      res.writeHead(429);
      res.end();

      return;
    }

    const headers: Record<string, string | number> = {
      "Accept-Ranges": "bytes",
      "Content-Type": "application/octet-stream",
      "Content-Length": range.end - range.start + 1,
      "Cache-Control": "no-store",
    };
    if (req.headers.range)
      headers["Content-Range"] = `bytes ${range.start}-${range.end}/${this.file.length}`;
    res.writeHead(req.headers.range ? 206 : 200, headers);
    if (req.method === "HEAD") {
      res.end();

      return;
    }

    this.readers++;

    const id = randomUUID();
    const controller = new AbortController();
    const stop = () => controller.abort();
    res.once("close", stop);
    this.abort.signal.addEventListener("abort", stop, { once: true });
    try {
      let position = range.start;

      while (position <= range.end) {
        controller.signal.throwIfAborted();

        // During initial probing (before duration is known), keep the selection tightly focused
        // on the exact pieces ffprobe is reading so peers do not scatter across the full 64 MB window.
        const probeWindow = Math.min(
          this.limits.windowBytes,
          Math.max(this.torrent.pieceLength * 2, 2 * 1024 ** 2),
        );
        const bytes = this.duration
          ? Math.min(
              this.limits.windowBytes,
              Math.ceil((this.file.length / this.duration) * this.limits.aheadSeconds),
            )
          : probeWindow;
        const index = this.updateWindow(id, position, bytes);
        const data = await this.piece(index, controller.signal);
        const offset = (this.file.offset + position) % this.torrent.pieceLength;
        const length = Math.min(data.length - offset, range.end - position + 1);
        if (length <= 0) throw new Error("Chunk inválido");

        for (let written = 0; written < length; written += HTTP_WRITE_SLICE_BYTES) {
          controller.signal.throwIfAborted();

          const sliceEnd = Math.min(length, written + HTTP_WRITE_SLICE_BYTES);
          if (!res.write(data.subarray(offset + written, offset + sliceEnd)))
            await once(res, "drain", { signal: controller.signal });
        }

        position += length;
      }

      res.end();
    } finally {
      this.readers--;
      this.release(id);
      res.removeListener("close", stop);
      this.abort.signal.removeEventListener("abort", stop);
    }
  }
  private bufferedBytes() {
    if (!this.windows.size) return this.cache.bytes;

    let bytes = 0;

    for (const window of this.windows.values()) {
      for (let index = window.start; index <= window.end; index++) {
        if (!this.cache.has(index)) break;
        bytes += this.torrent.pieceLength;
      }
    }

    return Math.min(this.cache.bytes, bytes);
  }
  private swarmState(): TorrentSwarmState {
    // When data is available in buffer (or player is paused/applying backpressure), never report stall.
    if (!this.waiting) return "connected";
    if (this.temporarilyUnavailable) return "temporarily_unavailable";
    if (this.recovering) return "recovering";

    return this.torrent.numPeers > 0 ? "buffering" : "waiting_peers";
  }
  metrics(): TorrentMetrics {
    return {
      peers: this.torrent.numPeers,
      downloadBytesPerSecond: this.torrent.downloadSpeed,
      receivedBytes: this.torrent.received,
      bufferBytes: this.bufferedBytes(),
      bufferSeconds: null,
      temporaryBytes: this.registration?.bytes ?? 0,
      cacheBytes: this.cache.bytes,
      swarm: this.swarmState(),
    };
  }
  observe(notify: (metrics: TorrentMetrics) => void) {
    this.interval = setInterval(() => {
      this.checkInactivityRecovery();
      notify(this.metrics());
      if (
        this.waiting &&
        !this.paused &&
        Date.now() - this.lastProgress > this.limits.stalledTimeoutMs
      )
        this.abort.abort();
    }, TORRENT_LIMITS.metricsIntervalMs);
    this.interval.unref();
  }
  async close() {
    if (this.closed) return;
    this.closed = true;
    this.abort.abort();
    clearInterval(this.interval);
    this.server.closeAllConnections();
    await new Promise<void>((resolve) => this.server.close(() => resolve()));
    if (this.releaseClient) await this.releaseClient();
    else await destroyClient(this.client);
    await this.registration?.close();
  }
}
