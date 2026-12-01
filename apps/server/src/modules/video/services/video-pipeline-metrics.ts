import { type EventLoopUtilization, monitorEventLoopDelay, performance } from "node:perf_hooks";

export type PipelineLogger = {
  info?: (context: Record<string, unknown>, message: string) => void;
  debug?: (context: Record<string, unknown>, message: string) => void;
  warn?: (context: Record<string, unknown>, message: string) => void;
};

export type VideoPipelineSnapshot = {
  intervalMs: number;
  video: {
    frames: number;
    fps: number;
    packets: number;
    sequenceGaps: number;
    frameIntervalP50Ms: number;
    frameIntervalP95Ms: number;
    frameIntervalP99Ms: number;
    frameIntervalMaxMs: number;
    stutterGapsOver100Ms: number;
  };
  audio: {
    packets: number;
    pps: number;
    intervalP50Ms: number;
    intervalP95Ms: number;
    intervalP99Ms: number;
    intervalMaxMs: number;
    underruns: number;
    queuedBytesMax: number;
  };
  avDriftMs: number;
  eventLoop: {
    delayP50Ms: number;
    delayP95Ms: number;
    delayP99Ms: number;
    utilization: number;
  };
  process: {
    cpuUserMs: number;
    cpuSystemMs: number;
    rssBytes: number;
    heapUsedBytes: number;
  };
};

function percentile(values: number[], p: number): number {
  if (!values.length) return 0;

  const sorted = [...values].sort((a, b) => a - b);
  const index = Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length));

  return Number(sorted[index]!.toFixed(2));
}

function round2(value: number): number {
  return Number(value.toFixed(2));
}

/**
 * Low-overhead monotonic telemetry for the real-time video/audio RTP pipeline.
 * Aggregates metrics over an interval rather than logging per packet.
 */
export class VideoPipelineMetrics {
  private readonly eld: ReturnType<typeof monitorEventLoopDelay>;
  private eluPrev: EventLoopUtilization;
  private cpuPrev = process.cpuUsage();
  private windowStartMs = performance.now();
  private timer?: ReturnType<typeof setInterval>;

  private videoFrames = 0;
  private videoPackets = 0;
  private videoSeqGaps = 0;
  private lastVideoSeq?: number;
  private lastVideoTs?: number;
  private lastVideoFrameAt?: number;
  private firstVideoTs?: number;
  private latestVideoMediaMs = 0;
  private videoFrameIntervals: number[] = [];
  private videoStutterGaps = 0;

  private audioPackets = 0;
  private lastAudioAt?: number;
  private firstAudioTs?: number;
  private latestAudioMediaMs = 0;
  private audioIntervals: number[] = [];
  private audioUnderruns = 0;
  private audioQueuedBytesMax = 0;

  constructor(
    private readonly logger?: PipelineLogger,
    private readonly intervalMs = 5000,
    private readonly verbose = process.env.VIDEO_METRICS_ENABLED === "true",
  ) {
    this.eld = monitorEventLoopDelay({ resolution: 10 });
    this.eluPrev = performance.eventLoopUtilization();
  }

  start() {
    this.windowStartMs = performance.now();
    this.eluPrev = performance.eventLoopUtilization();
    this.cpuPrev = process.cpuUsage();
    this.eld.enable();
    if (this.logger && (this.verbose || this.logger.debug)) {
      this.timer = setInterval(() => {
        const snap = this.flush();
        if (this.verbose) this.logger?.info?.({ metrics: snap }, "video pipeline metrics");
        else this.logger?.debug?.({ metrics: snap }, "video pipeline metrics");
      }, this.intervalMs);
      this.timer.unref();
    }
  }

  recordPacket(kind: "audio" | "video", packet: Buffer) {
    if (packet.length < 12) return;

    const now = performance.now();
    const seq = packet.readUInt16BE(2);
    const ts = packet.readUInt32BE(4);

    if (kind === "video") {
      this.videoPackets++;
      if (this.lastVideoSeq !== undefined) {
        const diff = (seq - this.lastVideoSeq) & 0xffff;
        if (diff > 1 && diff < 1000) this.videoSeqGaps += diff - 1;
      }

      this.lastVideoSeq = seq;
      this.firstVideoTs ??= ts;
      this.latestVideoMediaMs = (((ts - this.firstVideoTs) >>> 0) / 90000) * 1000;

      if (this.lastVideoTs !== ts) {
        this.videoFrames++;
        if (this.lastVideoFrameAt !== undefined) {
          const dt = now - this.lastVideoFrameAt;
          this.videoFrameIntervals.push(dt);
          if (dt > 100) this.videoStutterGaps++;
        }

        this.lastVideoFrameAt = now;
        this.lastVideoTs = ts;
      }
    } else {
      this.audioPackets++;
      this.firstAudioTs ??= ts;
      this.latestAudioMediaMs = (((ts - this.firstAudioTs) >>> 0) / 48000) * 1000;
      if (this.lastAudioAt !== undefined) this.audioIntervals.push(now - this.lastAudioAt);
      this.lastAudioAt = now;
    }
  }

  recordAudioQueue(queuedBytes: number) {
    if (queuedBytes > this.audioQueuedBytesMax) this.audioQueuedBytesMax = queuedBytes;
  }

  recordAudioUnderrun() {
    this.audioUnderruns++;
  }

  flush(): VideoPipelineSnapshot {
    const now = performance.now();
    const elapsedMs = Math.max(1, now - this.windowStartMs);
    const elapsedSec = elapsedMs / 1000;
    const elu = performance.eventLoopUtilization(this.eluPrev);
    const cpu = process.cpuUsage(this.cpuPrev);
    const mem = process.memoryUsage();
    const avDriftMs =
      this.firstVideoTs !== undefined && this.firstAudioTs !== undefined
        ? round2(this.latestVideoMediaMs - this.latestAudioMediaMs)
        : 0;

    const snapshot: VideoPipelineSnapshot = {
      intervalMs: Math.round(elapsedMs),
      video: {
        frames: this.videoFrames,
        fps: round2(this.videoFrames / elapsedSec),
        packets: this.videoPackets,
        sequenceGaps: this.videoSeqGaps,
        frameIntervalP50Ms: percentile(this.videoFrameIntervals, 50),
        frameIntervalP95Ms: percentile(this.videoFrameIntervals, 95),
        frameIntervalP99Ms: percentile(this.videoFrameIntervals, 99),
        frameIntervalMaxMs: this.videoFrameIntervals.length
          ? round2(Math.max(...this.videoFrameIntervals))
          : 0,
        stutterGapsOver100Ms: this.videoStutterGaps,
      },
      audio: {
        packets: this.audioPackets,
        pps: round2(this.audioPackets / elapsedSec),
        intervalP50Ms: percentile(this.audioIntervals, 50),
        intervalP95Ms: percentile(this.audioIntervals, 95),
        intervalP99Ms: percentile(this.audioIntervals, 99),
        intervalMaxMs: this.audioIntervals.length ? round2(Math.max(...this.audioIntervals)) : 0,
        underruns: this.audioUnderruns,
        queuedBytesMax: this.audioQueuedBytesMax,
      },
      avDriftMs,
      eventLoop: {
        delayP50Ms: round2(this.eld.percentile(50) / 1e6),
        delayP95Ms: round2(this.eld.percentile(95) / 1e6),
        delayP99Ms: round2(this.eld.percentile(99) / 1e6),
        utilization: Number(elu.utilization.toFixed(4)),
      },
      process: {
        cpuUserMs: round2(cpu.user / 1000),
        cpuSystemMs: round2(cpu.system / 1000),
        rssBytes: mem.rss,
        heapUsedBytes: mem.heapUsed,
      },
    };

    this.windowStartMs = now;
    this.eluPrev = performance.eventLoopUtilization();
    this.cpuPrev = process.cpuUsage();
    this.eld.reset();
    this.videoFrames = 0;
    this.videoPackets = 0;
    this.videoSeqGaps = 0;
    this.videoFrameIntervals = [];
    this.videoStutterGaps = 0;
    this.audioPackets = 0;
    this.audioIntervals = [];
    this.audioUnderruns = 0;
    this.audioQueuedBytesMax = 0;

    return snapshot;
  }

  stop() {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = undefined;
    }

    this.eld.disable();
  }
}
