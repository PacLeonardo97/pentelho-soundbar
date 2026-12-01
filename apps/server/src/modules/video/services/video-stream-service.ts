import { join } from "node:path";

import { type JoinRequest, type PublishedStream, Streams } from "@honeybbq/teamspeak/stream";
import type {
  TorrentMetrics,
  VideoItem,
  VideoPlaybackStatus,
  VideoProvider,
} from "@soundbot/shared";
import { MediaStream, MediaStreamTrack, RTCPeerConnection, RTCRtpCodecParameters } from "werift";
import { z } from "zod";

import { videoConfig as config } from "../../../config/video.js";
import { playback, ts } from "../../../core.js";
import { assertScopedPath } from "../../../infrastructure/scoped-files.js";
import { PaginationHandler } from "../../../shared/pagination-handler.js";
import type {
  ClaimedVideoPrefetch,
  MediaPrefetchService,
  PrefetchedVideoResult,
} from "../../queue/media-prefetch-service.js";
import { runMediaTool } from "../providers/local-video-provider.js";
import {
  type VideoMediaSource,
  YouTubeVideoProvider,
  youtubeVideoUrl,
} from "../providers/youtube-video-provider.js";
import { publicVideo, type VideoRepository } from "../repositories/video-repository.js";
import type { TorrentVideoProvider } from "../torrent/provider.js";
import type { PipelineLogger } from "./video-pipeline-metrics.js";
import { VideoRtpContinuity } from "./video-rtp-continuity.js";
import { VideoRtpSource } from "./video-rtp-source.js";

export const STREAM_BLOCK_REASON =
  "Ative VIDEO_ENABLED=true e reinicie o backend para usar o cliente com suporte a screen sharing.";
export function requireVideoStreaming(): never {
  throw Object.assign(new Error(STREAM_BLOCK_REASON), { statusCode: 503 });
}

type Peer = {
  pc: RTCPeerConnection;
  audio: MediaStreamTrack;
  video: MediaStreamTrack;
  connected: boolean;
};
export class VideoStreamService {
  get canPlay() {
    return Boolean(
      config.VIDEO_ENABLED && ts.streamClient && ts.status.connected && !playback.current,
    );
  }
  get isActive() {
    return Boolean(
      this.publication ||
      (this.status.currentVideo &&
        ["CONNECTING", "BUFFERING", "PLAYING", "PAUSED"].includes(this.status.state)),
    );
  }
  onEnded?: () => Promise<void>;
  private streams?: Streams;
  private publication?: PublishedStream;
  private source?: VideoRtpSource;
  private readonly peers = new Set<Peer>();
  private busy = false;
  private launched = false;
  private unsubscribe?: () => void;
  private firstVideo = false;
  private firstAudio = false;
  private generation = 0;
  private abort?: AbortController;
  private stopping?: Promise<VideoPlaybackStatus>;
  private firstTimestamp?: number;
  private progressAt = 0;
  private media?: VideoMediaSource;
  private offset = 0;
  private sourceGeneration = 0;
  private continuity = new VideoRtpContinuity(config.VIDEO_DEFAULT_FPS);
  readonly status: VideoPlaybackStatus = {
    state: "IDLE",
    available: config.VIDEO_ENABLED,
    currentVideo: null,
    position: 0,
    duration: null,
    volume: playback.musicVolume,
    viewers: 0,
    resolution: `${config.VIDEO_DEFAULT_WIDTH}x${config.VIDEO_DEFAULT_HEIGHT}`,
    fps: config.VIDEO_DEFAULT_FPS,
    bitrateKbps: config.VIDEO_DEFAULT_BITRATE_KBPS,
    seekable: false,
  };
  constructor(
    private readonly repository: VideoRepository,
    private readonly emit: (type: string, payload: unknown) => void,
    private readonly youtube = new YouTubeVideoProvider(),
    private readonly torrent?: TorrentVideoProvider,
    private readonly prefetch?: MediaPrefetchService,
    private readonly logger?: PipelineLogger,
  ) {}
  private state(state: VideoPlaybackStatus["state"]) {
    this.status.state = state;
    this.emit("video:state", { ...this.status, state: state.toLowerCase() });
  }
  async playInput(input: string) {
    const title = input.trim();
    if (!title) throw Object.assign(new Error("Informe o nome do vídeo"), { statusCode: 400 });
    if (/^https?:/i.test(title)) return this.play(youtubeVideoUrl(title), "youtube");

    const video = this.repository.list(new PaginationHandler({ page: "1", limit: "1" }), title)
      .data[0];
    if (video && config.VIDEO_LOCAL_ENABLED) return this.play(video.id);

    return this.play(title, "youtube");
  }
  async play(id: string, provider: VideoProvider = "local", claimed?: ClaimedVideoPrefetch) {
    try {
      if (!config.VIDEO_ENABLED) requireVideoStreaming();
      if (this.busy || this.publication)
        throw Object.assign(new Error("Já existe uma operação ou transmissão de vídeo"), {
          statusCode: 409,
        });
      if (playback.current)
        throw Object.assign(new Error("Pare a música ou efeito sonoro antes de iniciar vídeo"), {
          statusCode: 409,
        });

      const client = ts.streamClient;
      if (!client)
        throw Object.assign(new Error("Conecte o bot após habilitar VIDEO_ENABLED=true"), {
          statusCode: 409,
        });

      return await this.startStream(client, id, provider, claimed);
    } catch (error) {
      claimed?.dispose();
      throw error;
    }
  }
  private async startStream(
    client: NonNullable<typeof ts.streamClient>,
    id: string,
    provider: VideoProvider,
    claimed?: ClaimedVideoPrefetch,
  ) {
    this.status.volume = playback.musicVolume;
    this.busy = true;

    const generation = ++this.generation;
    this.abort = new AbortController();
    playback.mediaLock = true;
    delete this.status.error;
    this.state("RESOLVING");
    try {
      const resolved = await this.resolveOrConsumePrefetch(
        id,
        provider,
        this.abort.signal,
        claimed,
      );
      if (generation !== this.generation) throw new Error("Transmissão cancelada");
      this.status.currentVideo = resolved.video;
      this.media = resolved.source;
      this.status.duration = resolved.video.duration;
      this.status.seekable = true;

      if (generation !== this.generation) throw new Error("Transmissão cancelada");
      this.streams = new Streams(client);
      this.streams.on("error", (error) => this.failure(error));
      this.state("CONNECTING");
      this.publication = await this.streams.publish({
        name: this.status.currentVideo.title,
        source: "screen",
        audio: true,
        bitrate: config.VIDEO_DEFAULT_BITRATE_KBPS * 1000,
        signal: this.abort.signal,
      });
      this.emit("video:published", { videoId: this.status.currentVideo.id });
      this.prefetch?.sync();
      this.unsubscribe = client.on("disconnected", () => {
        void this.stop();
      });
      this.publication.on("request", (request) => {
        void this.accept(request).catch((error) => this.failure(error));
      });
      this.publication.on("ended", () => {
        if (this.status.state !== "STOPPING") void this.stop();
      });

      return this.status;
    } catch (error) {
      if (generation !== this.generation) throw error;
      await this.stop();
      this.status.error = error instanceof Error ? error.message : String(error);
      this.state("ERROR");
      throw error;
    } finally {
      this.busy = false;
    }
  }
  private torrentMetricsHandler(id: string, signal: AbortSignal) {
    return (metrics: TorrentMetrics) => {
      if (signal.aborted) return;
      this.status.torrent = metrics;
      this.emit("video:torrent", { videoId: id, ...metrics });
      if (this.status.state === "PLAYING" && metrics.swarm !== "connected") {
        this.state("BUFFERING");
      } else if (
        this.status.state === "BUFFERING" &&
        metrics.swarm === "connected" &&
        this.firstVideo
      ) {
        this.state("PLAYING");
      }
    };
  }
  private async resolveOrConsumePrefetch(
    id: string,
    provider: VideoProvider,
    signal: AbortSignal,
    claimed?: ClaimedVideoPrefetch,
  ): Promise<{ video: VideoItem; source: VideoMediaSource }> {
    const candidate = claimed ?? this.prefetch?.takeVideo(id, provider);
    if (candidate) {
      if (provider === "torrent") this.state("BUFFERING");

      const prefetched = await candidate.consume(
        signal,
        provider === "torrent" ? this.torrentMetricsHandler(id, signal) : undefined,
      );
      if (prefetched) return prefetched;
      signal.throwIfAborted();
    }

    return this.resolveMedia(id, provider, signal);
  }
  async prefetchMedia(video: VideoItem, signal: AbortSignal): Promise<PrefetchedVideoResult> {
    if (video.provider === "local") return this.resolveLocal(video.id, signal);
    if (video.provider === "youtube")
      return this.resolveYoutube(video.sourceUrl ?? video.id, signal);

    if (!this.torrent)
      throw Object.assign(new Error("Provider torrent indisponível"), { statusCode: 503 });

    const torrent = this.torrent;
    const opened = await torrent.prefetch(video.id, signal);

    return {
      video: opened.video,
      source: opened.source,
      promote: (playSignal, metrics) => torrent.promotePrefetched(video.id, playSignal, metrics),
      dispose: () => torrent.cancelPrefetch(),
    };
  }
  private resolveMedia(
    id: string,
    provider: VideoProvider,
    signal: AbortSignal,
  ): Promise<{ video: VideoItem; source: VideoMediaSource }> {
    const strategies: Record<
      VideoProvider,
      () => Promise<{ video: VideoItem; source: VideoMediaSource }>
    > = {
      local: () => this.resolveLocal(id, signal),
      youtube: () => this.resolveYoutube(id, signal),
      torrent: async () => {
        if (!this.torrent)
          throw Object.assign(new Error("Provider torrent indisponível"), { statusCode: 503 });
        this.state("BUFFERING");

        return this.torrent.open(id, signal, this.torrentMetricsHandler(id, signal));
      },
    };

    return strategies[provider]();
  }
  private async resolveYoutube(id: string, signal: AbortSignal) {
    const sourceUrl = /^https?:/i.test(id)
      ? id
      : (await this.youtube.search(id, signal))[0]?.sourceUrl;
    if (!sourceUrl) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

    return this.youtube.resolve(sourceUrl, signal);
  }
  private async resolveLocal(id: string, signal: AbortSignal) {
    if (!config.VIDEO_LOCAL_ENABLED)
      throw Object.assign(new Error("Biblioteca local desativada"), { statusCode: 503 });

    const row = this.repository.get(id);
    if (!row) throw Object.assign(new Error("Vídeo não encontrado"), { statusCode: 404 });

    const path = join(config.VIDEOS_PATH, row.stored_filename);
    assertScopedPath(config.VIDEOS_PATH, path);

    const probe = z
      .object({ streams: z.array(z.unknown()) })
      .parse(
        JSON.parse(
          await runMediaTool(
            "ffprobe",
            [
              "-v",
              "error",
              "-protocol_whitelist",
              "file,pipe",
              "-select_streams",
              "a",
              "-show_entries",
              "stream=codec_type",
              "-of",
              "json",
              path,
            ],
            signal,
          ),
        ),
      );

    return {
      video: publicVideo(row),
      source: { path, remote: false, hasAudio: probe.streams.length > 0 },
    };
  }
  private packet(kind: "audio" | "video", packet: Buffer) {
    if (![...this.peers].some((peer) => peer.connected)) return;

    const outgoing = this.continuity.packet(kind, packet);

    for (const peer of this.peers) if (peer.connected) peer[kind].writeRtp(outgoing);
    if (kind === "video" && packet.length >= 12) {
      const timestamp = packet.readUInt32BE(4);
      this.firstTimestamp ??= timestamp;
      this.status.position = this.offset + ((timestamp - this.firstTimestamp) >>> 0) / 90000;
      if (Date.now() - this.progressAt >= 500) {
        this.progressAt = Date.now();
        this.emit("video:progress", {
          videoId: this.status.currentVideo?.id,
          position: this.status.position,
          duration: this.status.duration,
        });
      }
    }

    if (kind === "video" && this.status.state === "BUFFERING") this.state("PLAYING");
    if (kind === "video" && !this.firstVideo) {
      this.firstVideo = true;
      this.state("PLAYING");
      this.emit("video:started", this.status.currentVideo);
    }

    if (kind === "audio" && !this.firstAudio) {
      this.firstAudio = true;
      this.emit("video:firstAudio", {});
    }
  }
  private async accept(request: JoinRequest) {
    const client = ts.streamClient;
    if (
      !client ||
      client.view.client(request.viewer.clientId)?.channelID !== client.channelID ||
      this.peers.size >= 8
    ) {
      await request.deny({ reason: "Canal diferente ou limite de espectadores" });

      return;
    }

    const iceServers = [];
    if (config.WEBRTC_STUN_URL) iceServers.push({ urls: config.WEBRTC_STUN_URL });
    if (config.WEBRTC_TURN_URL)
      iceServers.push({
        urls: config.WEBRTC_TURN_URL,
        username: config.WEBRTC_TURN_USERNAME,
        credential: config.WEBRTC_TURN_PASSWORD,
      });

    const pc = new RTCPeerConnection({
      iceServers,
      codecs: {
        audio: [
          new RTCRtpCodecParameters({
            mimeType: "audio/opus",
            clockRate: 48000,
            channels: 2,
            payloadType: 111,
          }),
        ],
        video: [
          new RTCRtpCodecParameters({ mimeType: "video/VP8", clockRate: 90000, payloadType: 96 }),
        ],
      },
    });
    const peer: Peer = {
      pc,
      audio: new MediaStreamTrack({ kind: "audio" }),
      video: new MediaStreamTrack({ kind: "video" }),
      connected: false,
    };
    const mediaStream = new MediaStream([peer.audio, peer.video]);
    this.peers.add(peer);
    pc.addTransceiver(peer.audio, { direction: "sendonly", streams: [mediaStream] });
    pc.addTransceiver(peer.video, { direction: "sendonly", streams: [mediaStream] });
    try {
      await pc.setLocalDescription(await pc.createOffer());

      const viewer = await request.accept(pc.localDescription!.sdp);
      pc.onIceCandidate.subscribe((candidate) => {
        if (candidate)
          void viewer
            .sendCandidate({
              candidate: candidate.candidate,
              sdpMid: candidate.sdpMid ?? null,
              sdpMLineIndex: candidate.sdpMLineIndex ?? null,
            })
            .catch((error) => this.failure(error));
      });
      viewer.on("answer", (sdp) => {
        void pc.setRemoteDescription({ type: "answer", sdp }).catch((error) => this.failure(error));
      });
      viewer.on("candidate", (candidate) => {
        void pc.addIceCandidate(candidate).catch((error) => this.failure(error));
      });
      viewer.on("closed", () => {
        this.peers.delete(peer);
        void pc.close();
        this.viewers();
      });
      pc.iceConnectionStateChange.subscribe((state) => {
        peer.connected = state === "connected" || state === "completed";
        this.viewers();
        if (peer.connected && !this.launched) {
          this.launched = true;
          this.state("BUFFERING");
          void this.launchSource().catch((error) => this.failure(error));
        }

        if (state === "failed") {
          this.peers.delete(peer);
          void pc.close();
          this.viewers();
        }
      });
    } catch (error) {
      this.peers.delete(peer);
      await pc.close();
      throw error;
    }
  }
  private async launchSource(refresh = false) {
    const generation = this.generation;
    const sourceGeneration = ++this.sourceGeneration;
    this.source?.close();
    this.source = undefined;
    if (refresh && this.status.currentVideo?.provider === "youtube") {
      const resolved = await this.youtube.resolve(
        this.status.currentVideo.sourceUrl!,
        this.abort?.signal,
      );
      if (generation !== this.generation) return;
      this.media = resolved.source;
    }

    if (!this.media || !this.status.duration || generation !== this.generation) return;
    this.firstTimestamp = undefined;
    this.continuity.segment();

    const source = new VideoRtpSource(
      (kind, packet) => {
        if (sourceGeneration === this.sourceGeneration) this.packet(kind, packet);
      },
      (error) => {
        if (sourceGeneration !== this.sourceGeneration) return;
        if (error && this.status.currentVideo?.provider === "youtube" && !refresh) {
          this.offset = this.status.position;
          void this.launchSource(true).catch((failure) => this.failure(failure));
        } else if (error) this.failure(error);
        else {
          this.emit("video:ended", this.status.currentVideo);
          void this.stop()
            .then(() => this.onEnded?.())
            .catch((error) => this.failure(error));
        }
      },
      this.logger,
    );
    this.source = source;
    source.hasAudio = this.media.hasAudio;
    if (this.status.state === "PAUSED") source.pause();
    await source.start(this.media.path, this.status.duration, {
      media: this.media,
      position: this.offset,
      volume: this.status.volume,
    });
  }
  async seek(position: number) {
    if (
      !this.status.seekable ||
      !this.status.currentVideo ||
      !this.status.duration ||
      !["CONNECTING", "BUFFERING", "PLAYING", "PAUSED"].includes(this.status.state)
    )
      throw Object.assign(new Error("Nenhum vídeo disponível para seek"), { statusCode: 409 });
    if (!Number.isFinite(position) || position < 0 || position > this.status.duration)
      throw Object.assign(new Error("Posição fora da duração do vídeo"), { statusCode: 400 });
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });
    this.busy = true;
    try {
      if (position === this.status.duration) {
        this.emit("video:ended", this.status.currentVideo);
        await this.stop();
        this.busy = false;
        await this.onEnded?.();

        return this.status;
      }

      this.offset = position;
      this.status.position = position;

      const paused = this.status.state === "PAUSED";
      if (this.status.currentVideo.provider === "torrent" && !paused && this.launched)
        this.state("BUFFERING");
      if (this.launched) await this.launchSource(true);
      this.state(this.status.state);
      this.emit("video:progress", {
        videoId: this.status.currentVideo?.id,
        position,
        duration: this.status.duration,
      });

      return this.status;
    } catch (error) {
      this.failure(error);
      throw error;
    } finally {
      this.busy = false;
    }
  }
  async volume(volume: number) {
    if (!Number.isInteger(volume) || volume < 0 || volume > 100)
      throw Object.assign(new Error("Volume deve estar entre 0 e 100"), { statusCode: 400 });
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });
    this.busy = true;
    try {
      this.source?.setVolume(volume);
      this.status.volume = volume;
      playback.setMusicVolume(volume);
      this.state(this.status.state);

      return this.status;
    } catch (error) {
      this.failure(error);
      throw error;
    } finally {
      this.busy = false;
    }
  }
  syncVolume(volume: number) {
    if (this.status.volume === volume) return;
    this.source?.setVolume(volume);
    this.status.volume = volume;
    this.state(this.status.state);
  }
  private viewers() {
    this.status.viewers = [...this.peers].filter((peer) => peer.connected).length;
    this.emit("video:viewers", { viewers: this.status.viewers });
  }
  private failure(error: unknown) {
    if (["IDLE", "STOPPING"].includes(this.status.state)) return;

    const message = error instanceof Error ? error.message : String(error);
    void this.stop().then(() => {
      this.status.error = message;
      this.state("ERROR");
      this.emit("video:error", { error: message });
    });
  }
  pause() {
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });
    if (this.status.state !== "PLAYING")
      throw Object.assign(new Error("Nenhum vídeo em reprodução"), { statusCode: 409 });
    this.source?.pause();
    this.torrent?.setPaused(true);
    this.state("PAUSED");
    this.emit("video:paused", this.status);

    return this.status;
  }
  resume() {
    if (this.busy)
      throw Object.assign(new Error("Operação de vídeo em andamento"), { statusCode: 409 });
    if (this.status.state !== "PAUSED")
      throw Object.assign(new Error("Nenhum vídeo pausado"), { statusCode: 409 });
    this.source?.resume();
    this.torrent?.setPaused(false);
    this.state(this.firstVideo ? "PLAYING" : "CONNECTING");
    this.emit("video:resumed", this.status);

    return this.status;
  }
  async stop() {
    if (this.stopping) return this.stopping;
    this.stopping = this.performStop().finally(() => {
      this.stopping = undefined;
    });

    return this.stopping;
  }
  private async performStop() {
    this.generation++;
    this.sourceGeneration++;
    this.abort?.abort();
    this.abort = undefined;
    this.state("STOPPING");
    this.source?.close();
    this.source = undefined;
    await this.torrent?.close();
    delete this.status.torrent;
    this.unsubscribe?.();
    this.unsubscribe = undefined;
    await Promise.all([...this.peers].map((peer) => peer.pc.close()));
    this.peers.clear();
    await this.publication?.stop().catch(() => {});
    this.publication = undefined;
    this.streams?.dispose();
    this.streams = undefined;
    playback.mediaLock = false;
    this.media = undefined;
    this.offset = 0;
    this.continuity = new VideoRtpContinuity(config.VIDEO_DEFAULT_FPS);
    this.status.seekable = false;
    this.launched = false;
    this.firstVideo = false;
    this.firstAudio = false;
    this.firstTimestamp = undefined;
    this.status.position = 0;
    this.status.duration = null;
    this.status.currentVideo = null;
    this.status.viewers = 0;
    this.state("IDLE");
    this.emit("video:stopped", {});

    return this.status;
  }
}
