type Callback = (error?: Error | null) => void;
type ReadCallback = (error: Error | null, buffer?: Buffer) => void;
export type ChunkOptions = {
  length: number;
  limitBytes: number;
  onEvict?: (index: number) => void;
};
/** RAM-only verified-piece LRU; no file data ever reaches the filesystem. */
export class BoundedChunkStore {
  private readonly chunks = new Map<number, Buffer>();
  private closed = false;
  bytes = 0;
  peakBytes = 0;
  evictions = 0;
  constructor(
    readonly chunkLength: number,
    private readonly options: ChunkOptions,
  ) {}
  has(index: number) {
    return this.chunks.has(index);
  }
  put(index: number, data: Buffer, callback: Callback = () => {}) {
    if (this.closed || data.length > this.options.limitBytes)
      return queueMicrotask(() => callback(new Error("Limite do cache temporário atingido")));

    const old = this.chunks.get(index);
    if (old) {
      this.bytes -= old.length;
      this.chunks.delete(index);
    }

    while (this.bytes + data.length > this.options.limitBytes) {
      const victim = this.chunks.keys().next().value;
      if (victim === undefined) break;
      this.evict(victim);
    }

    const copy = Buffer.from(data);
    this.chunks.set(index, copy);
    this.bytes += copy.length;
    this.peakBytes = Math.max(this.peakBytes, this.bytes);
    queueMicrotask(() => callback(null));
  }
  get(
    index: number,
    options: { offset?: number; length?: number } | ReadCallback,
    callback?: ReadCallback,
  ) {
    const done = typeof options === "function" ? options : callback!;
    const range = typeof options === "function" ? {} : options;
    const data = this.chunks.get(index);
    if (!data || this.closed)
      return queueMicrotask(() =>
        done(Object.assign(new Error("Chunk não disponível"), { code: "ENOENT" })),
      );
    this.chunks.delete(index);
    this.chunks.set(index, data);

    const offset = range.offset ?? 0;
    queueMicrotask(() =>
      done(null, data.subarray(offset, offset + (range.length ?? data.length - offset))),
    );
  }
  private evict(index: number) {
    const data = this.chunks.get(index);
    if (!data) return;
    this.bytes -= data.length;
    this.chunks.delete(index);
    this.evictions++;
    this.options.onEvict?.(index);
  }
  close(callback: Callback = () => {}) {
    this.closed = true;
    this.chunks.clear();
    this.bytes = 0;
    queueMicrotask(() => callback(null));
  }
  destroy(callback: Callback = () => {}) {
    this.close(callback);
  }
}
