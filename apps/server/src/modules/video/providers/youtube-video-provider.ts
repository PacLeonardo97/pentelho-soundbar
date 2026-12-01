import type { VideoItem } from "@soundbot/shared";

import { videoConfig as config } from "../../../config/video.js";
import { type YoutubeResult, ytdlpJson } from "../../music/providers/music-providers.js";

export type VideoMediaSource = {
  path: string;
  audioPath?: string;
  remote: boolean;
  internal?: boolean;
  hasAudio: boolean;
};

const idPattern = /^[\w-]{11}$/;
export function youtubeVideoUrl(input: string) {
  let url: URL;
  try {
    url = new URL(input);
  } catch {
    throw Object.assign(new Error("URL do YouTube inválida"), { statusCode: 400 });
  }

  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.port ||
    !["youtube.com", "www.youtube.com", "m.youtube.com", "music.youtube.com", "youtu.be"].includes(
      url.hostname,
    )
  )
    throw Object.assign(new Error("URL do YouTube não permitida"), { statusCode: 400 });

  const id =
    url.hostname === "youtu.be"
      ? url.pathname.slice(1)
      : /^\/(?:shorts|embed)\//.test(url.pathname)
        ? url.pathname.split("/")[2]
        : url.pathname === "/watch"
          ? url.searchParams.get("v")
          : null;
  if (!id || !idPattern.test(id))
    throw Object.assign(new Error("ID do YouTube inválido"), { statusCode: 400 });

  return `https://www.youtube.com/watch?v=${id}`;
}

export function youtubeMediaUrl(input: string | undefined) {
  if (!input) throw new Error("Fonte de vídeo indisponível");

  const url = new URL(input);
  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.port ||
    !url.hostname.endsWith(".googlevideo.com")
  )
    throw new Error("Fonte de vídeo não permitida");

  return url.href;
}

function item(data: YoutubeResult): VideoItem {
  if (!data.id || !idPattern.test(data.id)) throw new Error("ID do YouTube inválido");

  return {
    id: data.id,
    provider: "youtube",
    title: data.title || "Sem título",
    description: data.description || "",
    thumbnailUrl: `https://i.ytimg.com/vi/${data.id}/hqdefault.jpg`,
    duration: Number.isFinite(data.duration) ? data.duration : 0,
    width: data.width || 0,
    height: data.height || 0,
    fps: data.fps || 0,
    sizeBytes: 0,
    createdAt: "",
    sourceUrl: `https://www.youtube.com/watch?v=${data.id}`,
  };
}

export class YouTubeVideoProvider {
  private readonly cache = new Map<string, { expires: number; items: VideoItem[] }>();
  constructor(private readonly run: typeof ytdlpJson = ytdlpJson) {}
  private enabled() {
    if (!config.VIDEO_YOUTUBE_ENABLED)
      throw Object.assign(new Error("Vídeos do YouTube desativados"), { statusCode: 503 });
  }
  private async extract(target: string, signal?: AbortSignal, format?: string) {
    this.enabled();
    try {
      return await this.run(target, false, {
        timeoutMs:
          (format ? config.VIDEO_STREAM_TIMEOUT_SECONDS : config.VIDEO_SEARCH_TIMEOUT_SECONDS) *
          1000,
        signal,
        format,
      });
    } catch {
      throw Object.assign(
        new Error(
          signal?.aborted
            ? "Operação cancelada"
            : "Não foi possível acessar o vídeo no YouTube; verifique a disponibilidade e o yt-dlp",
        ),
        { statusCode: 502 },
      );
    }
  }
  async search(query: string, signal?: AbortSignal) {
    this.enabled();
    if (signal?.aborted) throw Object.assign(new Error("Operação cancelada"), { statusCode: 409 });
    if (!query.trim() || query.length > 2048)
      throw Object.assign(new Error("Busca de vídeo inválida"), { statusCode: 400 });

    const cached = this.cache.get(query);
    if (cached && cached.expires > Date.now()) return cached.items;

    const data = await this.extract(
      /^https?:/i.test(query)
        ? youtubeVideoUrl(query)
        : `ytsearch${config.VIDEO_SEARCH_LIMIT}:${query}`,
      signal,
    );
    const items = (data.entries || [data])
      .filter((entry) => entry.id && idPattern.test(entry.id))
      .map(item);
    if (this.cache.size >= 100) this.cache.delete(this.cache.keys().next().value!);
    this.cache.set(query, { expires: Date.now() + 60000, items });

    return items;
  }
  async resolve(
    input: string,
    signal?: AbortSignal,
  ): Promise<{ video: VideoItem; source: VideoMediaSource }> {
    const data = await this.extract(
      youtubeVideoUrl(input),
      signal,
      `bv[height<=${config.quality.height}][protocol=https]+ba[protocol=https]/b[height<=${config.quality.height}][protocol=https]`,
    );
    if (data.has_drm || data.is_live || data.live_status === "is_live" || !(data.duration > 0))
      throw Object.assign(
        new Error("Apenas vídeos gravados, acessíveis e sem DRM são suportados"),
        { statusCode: 422 },
      );

    const formats = data.requested_formats || [data];
    if (formats.some((format) => format.has_drm))
      throw Object.assign(new Error("Vídeos com DRM não são suportados"), { statusCode: 422 });

    const video = formats.find((format) => format.vcodec && format.vcodec !== "none");
    const audio = formats.find((format) => format.acodec && format.acodec !== "none");
    if (!video)
      throw Object.assign(new Error("Nenhuma fonte progressiva de vídeo disponível"), {
        statusCode: 422,
      });

    return {
      video: item(data),
      source: {
        path: youtubeMediaUrl(video.url),
        audioPath: audio && audio !== video ? youtubeMediaUrl(audio.url) : undefined,
        remote: true,
        hasAudio: Boolean(audio),
      },
    };
  }
}
