import { type ChildProcess, spawn } from "node:child_process";
import { PassThrough } from "node:stream";

export type AudioInput = { path?: string; url?: string; seekMs?: number; volume?: number };

/** Decoded PCM, bounded to eight seconds; pipe backpressure stops further decoding. */
export class AudioPipeline {
  readonly pcm = new PassThrough({ highWaterMark: 48000 * 2 * 2 * 8 });
  private readonly decoder: ChildProcess;
  private readonly source?: ChildProcess;
  private readonly decoderExit: Promise<number | null>;
  private readonly sourceExit?: Promise<number | null>;
  private startup?: NodeJS.Timeout;
  private failure?: Error;
  private disposed = false;

  constructor(input: AudioInput) {
    const args = ["-hide_banner", "-loglevel", "error", "-nostdin", "-i", input.path ?? "pipe:0"];
    if (input.seekMs) args.push("-ss", String(input.seekMs / 1000));
    if (input.volume !== undefined) args.push("-af", `volume=${input.volume}`);
    args.push("-f", "s16le", "-ar", "48000", "-ac", "2", "pipe:1");
    this.decoder = spawn("ffmpeg", args, {
      stdio: [input.url ? "pipe" : "ignore", "pipe", "ignore"],
    });
    this.decoderExit = new Promise((resolve) => this.decoder.once("close", resolve));
    this.decoder.on("error", (error) => this.fail(error));
    this.decoder.stdin?.on("error", () => {});
    this.decoder.stdout!.once("data", () => this.clearStartup());
    this.decoder.stdout!.pipe(this.pcm);
    if (input.url) {
      this.source = spawn(
        process.env.YTDLP_PATH || "yt-dlp",
        ["--ignore-config", "--no-playlist", "-f", "bestaudio/best", "-o", "-", "--", input.url],
        { stdio: ["ignore", "pipe", "ignore"] },
      );
      this.sourceExit = new Promise((resolve) => this.source!.once("close", resolve));
      this.source.on("error", (error) => this.fail(error));
      this.source.stdout!.pipe(this.decoder.stdin!);
    }

    this.startup = setTimeout(
      () => this.fail(new Error("Tempo limite aguardando áudio")),
      Math.max(1, Number(process.env.MUSIC_STREAM_TIMEOUT_SECONDS || 30)) * 1000,
    );
  }
  private clearStartup() {
    if (this.startup) clearTimeout(this.startup);
    this.startup = undefined;
  }
  private fail(error: Error) {
    this.failure = error;
    this.close();
  }
  get bufferedBytes() {
    return this.pcm.readableLength + this.pcm.writableLength;
  }
  get error() {
    return this.failure;
  }
  async validate() {
    if (this.failure) throw this.failure;
    if ((await this.decoderExit) !== 0) throw new Error("Falha na decodificação do áudio");
    if (this.sourceExit && (await this.sourceExit) !== 0)
      throw new Error("Falha ao obter áudio do provedor");
  }
  pause() {
    this.decoder.kill("SIGSTOP");
    this.source?.kill("SIGSTOP");
  }
  resume() {
    this.source?.kill("SIGCONT");
    this.decoder.kill("SIGCONT");
  }
  close() {
    if (this.disposed) return;
    this.disposed = true;
    this.clearStartup();
    this.resume();
    this.source?.kill("SIGKILL");
    this.decoder.kill("SIGKILL");
    this.pcm.destroy();
  }
}
