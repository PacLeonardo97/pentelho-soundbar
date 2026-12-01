import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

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

export class TorrentSession {
  readonly abort = new AbortController();
  private readonly windows = new Map<string, { start: number; end: number }>();
  private readonly server = createServer((req, res) => {
    void this.request(req, res).catch(() => {
      if (!res.headersSent) res.writeHead(503);
      res.end();
    });
  });
  private readonly token = randomUUID();
  private readers = 0;
  private closed = false;
  private duration: number | null = null;
  private lastProgress = Date.now();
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
    } = TORRENT_LIMITS,
    private readonly registration?: { bytes: number; close: () => Promise<void> },
    private readonly releaseClient?: () => Promise<void>,
  ) {
    torrent.on("download", () => {
      this.lastProgress = Date.now();
    });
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
    const end = Date.now() + this.limits.stalledTimeoutMs;
    let prioritized = false;

    while (!this.cache.has(index)) {
      signal.throwIfAborted();
      this.abort.signal.throwIfAborted();
      if (this.torrent.destroyed) throw torrentError("Sessão torrent encerrada", 409);
      if (Date.now() > end)
        throw torrentError(
          this.torrent.numPeers
            ? "Buffer insuficiente: sem progresso no torrent"
            : "Nenhum peer disponibilizou o arquivo",
          504,
        );
      this.waiting = true;
      // Mark the missing piece critical once per wait instead of churning all peer selections every 100 ms.
      if (!prioritized) {
        this.torrent.critical(index, index);
        prioritized = true;
      }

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

    return new Promise<Buffer>((resolve, reject) =>
      this.torrent.store.get(index, {}, (error, data) =>
        error || !data ? reject(error ?? new Error("Chunk indisponível")) : resolve(data),
      ),
    );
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
  metrics() {
    return {
      peers: this.torrent.numPeers,
      downloadBytesPerSecond: this.torrent.downloadSpeed,
      receivedBytes: this.torrent.received,
      bufferBytes: this.bufferedBytes(),
      bufferSeconds: null,
      temporaryBytes: this.registration?.bytes ?? 0,
      cacheBytes: this.cache.bytes,
      swarm: this.waiting ? (this.torrent.numPeers ? "buffering" : "waiting_peers") : "connected",
    };
  }
  observe(notify: (metrics: ReturnType<TorrentSession["metrics"]>) => void) {
    this.interval = setInterval(() => {
      notify(this.metrics());
      if (this.waiting && Date.now() - this.lastProgress > this.limits.stalledTimeoutMs)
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
