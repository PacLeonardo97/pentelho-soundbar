import { type ChildProcess, spawn } from "node:child_process";
import { randomInt } from "node:crypto";
import { createSocket, type Socket } from "node:dgram";
import { performance } from "node:perf_hooks";
import { setTimeout as delay } from "node:timers/promises";

import OpusScript from "opusscript";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { videoConfig as config } from "../../../config/video.js";
import { AudioFrameClock } from "../../audio/audio-clock.js";
import { applyPcmVolume } from "../../audio/pcm-volume.js";
import type { VideoMediaSource } from "../providers/youtube-video-provider.js";
import { type PipelineLogger, VideoPipelineMetrics } from "./video-pipeline-metrics.js";

const PCM_FRAME_BYTES = 3840; // 20 ms @ 48 kHz stereo s16le
const AUDIO_FRAME_MS = 20;
const AUDIO_LEAD_LIMIT_MS = 20;
const UDP_RECV_BUFFER_BYTES = 4 * 1024 * 1024;

export class VideoRtpSource {
  private child?: ChildProcess;
  private readonly sockets: Socket[] = [];
  private cancelled = false;
  private volume = 100;
  private readonly clock = new AudioFrameClock();
  private firstVideoRtpTs?: number;
  private lastVideoRtpTs?: number;
  private latestVideoMediaMs = 0;
  private latestVideoWallMs?: number;
  private wakeAudio?: () => void;
  readonly metrics: VideoPipelineMetrics;
  constructor(
    private readonly send: (kind: "audio" | "video", packet: Buffer) => void,
    private readonly ended: (error?: Error) => void,
    logger?: PipelineLogger,
  ) {
    this.metrics = new VideoPipelineMetrics(logger);
  }
  private notifyAudio() {
    const fn = this.wakeAudio;
    this.wakeAudio = undefined;
    fn?.();
  }
  private async listen(kind: "audio" | "video") {
    const socket = createSocket("udp4");
    this.sockets.push(socket);
    socket.on("message", (packet) => {
      if (!this.cancelled && !this.paused) {
        if (kind === "video" && packet.length >= 12) {
          const ts = packet.readUInt32BE(4);
          if (this.lastVideoRtpTs !== ts) {
            this.firstVideoRtpTs ??= ts;
            this.lastVideoRtpTs = ts;
            this.latestVideoMediaMs = (((ts - this.firstVideoRtpTs) >>> 0) / 90000) * 1000;
            this.latestVideoWallMs = performance.now();
            this.notifyAudio();
          }
        }

        this.metrics.recordPacket(kind, packet);
        this.send(kind, packet);
      }
    });
    await new Promise<void>((resolve, reject) => {
      socket.once("error", reject);
      socket.once("close", () => reject(new Error("Transmissão cancelada")));
      socket.bind(0, "127.0.0.1", () => {
        try {
          socket.setRecvBufferSize(UDP_RECV_BUFFER_BYTES);
        } catch {
          // OS may cap SO_RCVBUF below 4 MB; keep kernel maximum.
        }

        resolve();
      });
    });

    return socket.address().port;
  }
  async start(
    path: string,
    duration: number,
    options: { position?: number; volume?: number; media?: VideoMediaSource } = {},
  ) {
    const position = options.position ?? 0;
    const quality = config.quality;
    const media = options.media;
    const useSilentAudio = !media?.audioPath && !this.hasAudio;
    const input = (target: string) => [
      "-re",
      "-protocol_whitelist",
      media?.internal ? "http,tcp" : media?.remote ? "https,tls,tcp" : "file,pipe",
      ...(media?.remote
        ? [
            "-rw_timeout",
            String(
              (media.internal
                ? Math.ceil(TORRENT_LIMITS.stalledTimeoutMs / 1000)
                : config.VIDEO_STREAM_TIMEOUT_SECONDS) * 1000000,
            ),
          ]
        : []),
      ...(media?.internal ? ["-format_whitelist", "mov,matroska,webm,avi"] : []),
      "-ss",
      String(position),
      "-i",
      target,
    ];
    this.setVolume(options.volume ?? 100);

    const video = await this.listen("video");
    if (this.cancelled) return;

    const audioMap = media?.audioPath ? "1:a:0" : useSilentAudio ? "1:a:0" : "0:a:0";
    const maxrateKbps = Math.round(quality.bitrateKbps * 1.25);
    const args = [
      "-hide_banner",
      "-loglevel",
      "error",
      "-nostdin",
      ...input(path),
      ...(media?.audioPath ? input(media.audioPath) : []),
      ...(useSilentAudio
        ? ["-re", "-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=48000"]
        : []),
      "-map",
      "0:v:0",
      "-an",
      "-t",
      String(duration - position),
      "-vf",
      `scale=${quality.width}:${quality.height}:force_original_aspect_ratio=decrease:force_divisible_by=2,fps=${quality.fps}`,
      "-c:v",
      "libvpx",
      "-deadline",
      "realtime",
      "-cpu-used",
      "8",
      "-threads",
      "2",
      "-lag-in-frames",
      "0",
      "-auto-alt-ref",
      "0",
      "-error-resilient",
      "1",
      "-b:v",
      `${quality.bitrateKbps}k`,
      "-maxrate",
      `${maxrateKbps}k`,
      "-bufsize",
      `${quality.bitrateKbps}k`,
      "-g",
      String(quality.fps),
      "-payload_type",
      "96",
      "-f",
      "rtp",
      `rtp://127.0.0.1:${video}?pkt_size=1200`,
      "-map",
      audioMap,
      "-vn",
      "-t",
      String(duration - position),
      ...(useSilentAudio ? [] : ["-af", "aresample=async=1:first_pts=0"]),
      "-ac",
      "2",
      "-ar",
      "48000",
      "-c:a",
      "pcm_s16le",
      "-f",
      "s16le",
      "pipe:1",
    ];
    this.metrics.start();
    this.child = spawn("ffmpeg", args, { stdio: ["ignore", "pipe", "pipe"] });

    if (this.paused) this.child.kill("SIGSTOP");

    const audio = this.transmitAudio(this.child);
    // Attach rejection handling immediately, even if FFmpeg has not closed yet.
    const audioResult = audio.then(
      () => undefined,
      (error: unknown) => error,
    );

    let stderr = "";
    this.child.stderr?.on("data", (chunk: Buffer) => {
      stderr = (stderr + chunk.toString()).slice(-2000);
    });
    this.child.once("error", (error) => {
      this.metrics.stop();
      if (!this.cancelled) this.ended(error);
    });
    this.child.once("close", (code) => {
      this.metrics.stop();
      void audioResult.then((audioError) => {
        if (this.cancelled) return;
        this.ended(
          code === 0 && !audioError
            ? undefined
            : new Error(
                `FFmpeg de vídeo falhou (${code}): ${stderr.replaceAll(path, "[video]").replace(/https?:\/\/[^\s"'<>]+/g, "[remote]") || "Falha no processamento de áudio"}`,
              ),
        );
      });
    });
  }
  private async transmitAudio(child: ChildProcess) {
    const encoder = new OpusScript(48000, 2, OpusScript.Application.AUDIO);
    encoder.encoderCTL(4002, config.quality.audioBitrateKbps * 1000);

    const chunks: Buffer[] = [];
    let headOffset = 0;
    let queuedBytes = 0;
    let streamEnded = false;
    let streamError: Error | undefined;

    const waitForSignal = (timeoutMs?: number) =>
      new Promise<void>((resolve) => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const done = () => {
          if (timer) clearTimeout(timer);
          if (this.wakeAudio === done) this.wakeAudio = undefined;
          resolve();
        };

        this.wakeAudio = done;
        if (timeoutMs !== undefined) timer = setTimeout(done, timeoutMs);
      });

    const readFrame = (dest: Buffer) => {
      let written = 0;

      while (written < PCM_FRAME_BYTES) {
        const head = chunks[0]!;
        const available = head.length - headOffset;
        const take = Math.min(PCM_FRAME_BYTES - written, available);
        head.copy(dest, written, headOffset, headOffset + take);
        written += take;
        headOffset += take;
        queuedBytes -= take;
        if (headOffset >= head.length) {
          chunks.shift();
          headOffset = 0;
        }
      }
    };

    const pcmFrame = Buffer.allocUnsafe(PCM_FRAME_BYTES);
    let audioFrameIndex = 0;
    let sequence = randomInt(65536);
    let timestamp = randomInt(0x100000000);
    const ssrc = randomInt(0x100000000);

    const stdout = child.stdout;
    if (!stdout) {
      encoder.delete();
      throw new Error("Saída PCM indisponível");
    }

    // Drain stdout continuously so OS pipe:1 backpressure can never stall FFmpeg's video muxer.
    const onData = (chunk: Buffer) => {
      if (this.cancelled) return;
      chunks.push(chunk);
      queuedBytes += chunk.length;
      this.metrics.recordAudioQueue(queuedBytes);
      if (queuedBytes >= PCM_FRAME_BYTES) this.notifyAudio();
    };

    const onEnd = () => {
      streamEnded = true;
      this.notifyAudio();
    };

    const onError = (error: Error) => {
      streamError = error;
      streamEnded = true;
      this.notifyAudio();
    };

    stdout.on("data", onData);
    stdout.once("end", onEnd);
    stdout.once("close", onEnd);
    stdout.once("error", onError);

    try {
      while (!this.cancelled) {
        if (queuedBytes < PCM_FRAME_BYTES) {
          if (streamEnded) {
            if (streamError) throw streamError;

            return;
          }

          await waitForSignal();
          continue;
        }

        while (this.paused && !this.cancelled) await delay(20);
        if (this.cancelled) return;

        const audioMediaMs = audioFrameIndex * AUDIO_FRAME_MS;

        if (!streamEnded) {
          // Wait for the first video frame so both RTP streams start on the same monotonic reference.
          if (this.latestVideoWallMs === undefined) {
            await waitForSignal(AUDIO_FRAME_MS);
            continue;
          }

          // Never let audio run ahead of the live video RTP clock (startup pre-roll or torrent buffering).
          if (audioMediaMs > this.latestVideoMediaMs + AUDIO_LEAD_LIMIT_MS) {
            await waitForSignal(AUDIO_FRAME_MS);
            continue;
          }

          const targetWallMs = this.latestVideoWallMs + (audioMediaMs - this.latestVideoMediaMs);
          const remainingMs = targetWallMs - performance.now();
          if (remainingMs > 1) {
            await waitForSignal(Math.min(remainingMs, AUDIO_FRAME_MS));
            continue;
          }
        } else {
          await this.clock.wait();
        }

        if (this.cancelled) return;
        if (this.paused) continue;

        readFrame(pcmFrame);
        audioFrameIndex++;

        const payload = encoder.encode(applyPcmVolume(pcmFrame, this.volume), 960);
        const packet = Buffer.allocUnsafe(12 + payload.length);
        packet[0] = 0x80;
        packet[1] = 111;
        packet.writeUInt16BE(sequence++ & 0xffff, 2);
        packet.writeUInt32BE(timestamp, 4);
        packet.writeUInt32BE(ssrc, 8);
        payload.copy(packet, 12);
        timestamp = (timestamp + 960) >>> 0;
        this.metrics.recordPacket("audio", packet);
        this.send("audio", packet);
      }
    } finally {
      this.wakeAudio = undefined;
      stdout.removeListener("data", onData);
      stdout.removeListener("end", onEnd);
      stdout.removeListener("close", onEnd);
      stdout.removeListener("error", onError);
      encoder.delete();
    }
  }
  setVolume(volume: number) {
    this.volume = volume;
  }

  hasAudio = true;
  private paused = false;
  pause() {
    this.paused = true;
    this.child?.kill("SIGSTOP");
  }
  resume() {
    this.paused = false;
    this.clock.reset();
    this.child?.kill("SIGCONT");
  }
  close() {
    if (this.cancelled) return;
    this.cancelled = true;
    this.notifyAudio();
    this.metrics.stop();
    this.resume();
    this.child?.kill("SIGKILL");
    this.child?.stdout?.destroy();

    for (const socket of this.sockets) {
      try {
        socket.close();
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "ERR_SOCKET_DGRAM_NOT_RUNNING") throw error;
      }
    }
  }
}
