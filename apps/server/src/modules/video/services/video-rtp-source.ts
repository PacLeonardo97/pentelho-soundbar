import { type ChildProcess, spawn } from "node:child_process";
import { randomInt } from "node:crypto";
import { createSocket, type Socket } from "node:dgram";
import { setTimeout as delay } from "node:timers/promises";

import OpusScript from "opusscript";

import { TORRENT_LIMITS } from "../../../config/constants/torrent.constants.js";
import { videoConfig as config } from "../../../config/video.js";
import { AudioFrameClock } from "../../audio/audio-clock.js";
import { applyPcmVolume } from "../../audio/pcm-volume.js";
import type { VideoMediaSource } from "../providers/youtube-video-provider.js";

export class VideoRtpSource {
  private child?: ChildProcess;
  private readonly sockets: Socket[] = [];
  private cancelled = false;
  private volume = 100;
  private readonly clock = new AudioFrameClock();
  constructor(
    private readonly send: (kind: "audio" | "video", packet: Buffer) => void,
    private readonly ended: (error?: Error) => void,
  ) {}
  private async listen(kind: "audio" | "video") {
    const socket = createSocket("udp4");
    this.sockets.push(socket);
    socket.on("message", (packet) => {
      if (!this.cancelled && !this.paused) this.send(kind, packet);
    });
    await new Promise<void>((resolve, reject) => {
      socket.once("error", reject);
      socket.once("close", () => reject(new Error("Transmissão cancelada")));
      socket.bind(0, "127.0.0.1", resolve);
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

    const args = [
      "-hide_banner",
      "-loglevel",
      "error",
      "-nostdin",
      ...input(path),
      ...(media?.audioPath ? input(media.audioPath) : []),
      "-re",
      "-f",
      "lavfi",
      "-i",
      "anullsrc=channel_layout=stereo:sample_rate=48000",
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
      "-b:v",
      `${quality.bitrateKbps}k`,
      "-g",
      String(quality.fps),
      "-payload_type",
      "96",
      "-f",
      "rtp",
      `rtp://127.0.0.1:${video}?pkt_size=1200`,
      "-map",
      "1:a:0",
      "-vn",
      "-t",
      String(duration - position),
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
    // Pick the original soundtrack when present; the caller probes it before starting.
    args[args.indexOf("1:a:0")] = media?.audioPath ? "1:a:0" : this.hasAudio ? "0:a:0" : "1:a:0";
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
      if (!this.cancelled) this.ended(error);
    });
    this.child.once("close", (code) => {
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

    let buffer = Buffer.alloc(0);
    let sequence = randomInt(65536);
    let timestamp = randomInt(0x100000000);
    const ssrc = randomInt(0x100000000);
    try {
      if (!child.stdout) throw new Error("Saída PCM indisponível");

      for await (const chunk of child.stdout) {
        buffer = Buffer.concat([buffer, chunk as Buffer]);

        while (buffer.length >= 3840 && !this.cancelled) {
          while (this.paused && !this.cancelled) await delay(20);
          if (this.cancelled) return;
          await this.clock.wait();
          if (this.cancelled) return;
          if (this.paused) continue;

          const pcm = buffer.subarray(0, 3840);
          buffer = buffer.subarray(3840);

          const payload = encoder.encode(applyPcmVolume(pcm, this.volume), 960);
          const header = Buffer.alloc(12);
          header[0] = 0x80;
          header[1] = 111;
          header.writeUInt16BE(sequence++ & 0xffff, 2);
          header.writeUInt32BE(timestamp, 4);
          header.writeUInt32BE(ssrc, 8);
          timestamp = (timestamp + 960) >>> 0;
          this.send("audio", Buffer.concat([header, payload]));
        }
      }
    } finally {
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
