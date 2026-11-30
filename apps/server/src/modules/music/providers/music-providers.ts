import { spawn } from "node:child_process";

import {
  MUSIC_MAX_PLAYLIST_SIZE,
  MUSIC_SEARCH_LIMIT,
  YTDLP_PATH,
} from "../../../config/constants/music.constants.js";
import { environment } from "../../../config/env.js";
import { operational } from "../../../config/operational.js";
import { settings } from "../../../config/settings.js";

export type YoutubeResult = {
  id?: string;
  title?: string;
  artist?: string;
  uploader?: string;
  channel?: string;
  album?: string;
  duration: number;
  thumbnail?: string;
  entries?: YoutubeResult[];
  description?: string;
  width?: number;
  height?: number;
  fps?: number;
  live_status?: string;
  is_live?: boolean;
  has_drm?: boolean;
  url?: string;
  vcodec?: string;
  acodec?: string;
  requested_formats?: YoutubeResult[];
};
type SpotifyTrack = {
  id: string;
  name: string;
  type?: string;
  artists?: { name: string }[];
  album?: { name?: string; images?: { url: string }[] };
  duration_ms?: number;
  external_urls?: { spotify?: string };
};
type SpotifyResponse = SpotifyTrack & {
  tracks?: { items?: SpotifyTrack[] };
  items?: { item?: SpotifyTrack; track?: SpotifyTrack }[];
  images?: { url: string }[];
};
export type MusicTrack = {
  provider: "youtube" | "youtube_music" | "spotify";
  providerId: string;
  title: string;
  artist: string;
  album: string | null;
  durationMs: number | null;
  thumbnail: string | null;
  url: string;
  playable: boolean;
  type: "track";
};
export type MusicProvider = {
  name: MusicTrack["provider"];
  supportsUrl(url: URL): boolean;
  search(query: string, limit: number): Promise<MusicTrack[]>;
  resolve(url: URL): Promise<MusicTrack>;
  getPlaylist(url: URL, limit: number): Promise<MusicTrack[]>;
};

const timeout = () => operational.MUSIC_SEARCH_TIMEOUT_SECONDS * 1000;
const videoId = /^[A-Za-z0-9_-]{11}$/;
const listId = /^[A-Za-z0-9_-]{10,100}$/;
export function classifyMusicInput(input: string): URL | null {
  if (!/^https?:\/\//i.test(input)) return null;

  const authority = input.match(/^https?:\/\/([^/?#]+)/i)?.[1] || "";
  if (/:\d+$/.test(authority)) throw new Error("Porta não permitida");

  const u = new URL(input);
  if (
    u.protocol !== "https:" ||
    u.username ||
    u.password ||
    u.port ||
    ![
      "youtube.com",
      "www.youtube.com",
      "music.youtube.com",
      "youtu.be",
      "open.spotify.com",
    ].includes(u.hostname)
  )
    throw new Error("URL de música não suportada");

  return u;
}

function ytUrl(u: URL) {
  const id = u.hostname === "youtu.be" ? u.pathname.slice(1) : u.searchParams.get("v");
  if (!id || !videoId.test(id)) throw new Error("Link de vídeo inválido");

  return `https://${u.hostname === "music.youtube.com" ? "music.youtube.com" : "www.youtube.com"}/watch?v=${id}`;
}

export async function ytdlpJson(
  target: string,
  playlist = false,
  options: { binary?: string; timeoutMs?: number; signal?: AbortSignal; format?: string } = {},
): Promise<YoutubeResult> {
  const args = [
    "--dump-single-json",
    "--skip-download",
    "--no-warnings",
    "--no-playlist",
    "--ignore-config",
    "--socket-timeout",
    "5",
    "--retries",
    "0",
    "--extractor-retries",
    "0",
  ];
  if (playlist)
    args.splice(
      args.indexOf("--no-playlist"),
      1,
      "--flat-playlist",
      "--playlist-end",
      String(MUSIC_MAX_PLAYLIST_SIZE),
    );
  else if (target.startsWith("ytsearch")) args.push("--flat-playlist");
  if (options.format) args.push("--format", options.format);
  args.push("--", target);

  return new Promise((resolve, reject) => {
    if (options.signal?.aborted) {
      reject(new Error("Operação cancelada"));

      return;
    }

    const child = spawn(options.binary ?? YTDLP_PATH, args, {
      stdio: ["ignore", "pipe", "pipe"],
    });
    const abort = () => {
      child.kill("SIGKILL");
      reject(new Error("Operação cancelada"));
    };

    options.signal?.addEventListener("abort", abort, { once: true });

    let output = "";
    let err = "";
    let expired = false;
    let tooLarge = false;
    let spawnError: Error | undefined;
    const timer = setTimeout(() => {
      expired = true;
      child.kill("SIGKILL");
      reject(
        new Error(
          `Busca excedeu ${Math.round((options.timeoutMs ?? timeout()) / 1000)} segundos; verifique o acesso ao YouTube e tente novamente`,
        ),
      );
    }, options.timeoutMs ?? timeout());
    child.stdout.on("data", (c) => {
      output += String(c);
      if (output.length > 5_000_000) {
        tooLarge = true;
        child.kill("SIGKILL");
      }
    });
    child.stderr.on("data", (c) => {
      err = (err + String(c)).slice(-2000);
    });
    child.on("error", (e) => {
      spawnError = e;
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      options.signal?.removeEventListener("abort", abort);
      if (expired) return;
      if (tooLarge) {
        reject(new Error("Resposta do provedor excedeu o limite"));

        return;
      }

      if (spawnError) {
        reject(new Error(`Não foi possível iniciar yt-dlp: ${spawnError.message}`));

        return;
      }

      if (code !== 0) {
        reject(
          new Error(
            `yt-dlp falhou: ${err.trim().slice(0, 500) || `processo encerrado com sinal (código ${code})`}`,
          ),
        );

        return;
      }

      try {
        resolve(JSON.parse(output));
      } catch {
        reject(new Error("Resposta inválida do yt-dlp"));
      }
    });
  });
}

function ytTrack(data: YoutubeResult, provider: "youtube" | "youtube_music"): MusicTrack {
  const id = String(data.id || "");
  if (!videoId.test(id)) throw new Error("ID de vídeo inválido");

  const host = provider === "youtube_music" ? "music.youtube.com" : "www.youtube.com";

  return {
    provider,
    providerId: id,
    title: String(data.title || "Sem título"),
    artist: String(data.artist || data.uploader || data.channel || "Desconhecido"),
    album: data.album || null,
    durationMs: Number.isFinite(data.duration) ? Math.round(data.duration * 1000) : null,
    thumbnail: typeof data.thumbnail === "string" ? data.thumbnail : null,
    url: `https://${host}/watch?v=${id}`,
    playable: true,
    type: "track",
  };
}

export class YouTubeProvider implements MusicProvider {
  name: MusicTrack["provider"] = "youtube";
  supportsUrl(u: URL) {
    return ["youtube.com", "www.youtube.com", "youtu.be"].includes(u.hostname);
  }
  async search(query: string, limit: number) {
    const data = await ytdlpJson(
      `ytsearch${Math.min(MUSIC_SEARCH_LIMIT, Math.max(1, limit))}:${query}`,
    );

    return (data.entries || []).filter(Boolean).map((x) => ytTrack(x, "youtube"));
  }
  async resolve(u: URL) {
    return ytTrack(await ytdlpJson(ytUrl(u)), "youtube");
  }
  async getPlaylist(u: URL, limit: number) {
    const id = u.searchParams.get("list");
    if (!id || !listId.test(id)) throw new Error("Playlist inválida");

    const data = await ytdlpJson(`https://www.youtube.com/playlist?list=${id}`, true);

    return (data.entries || [])
      .slice(0, limit)
      .filter(Boolean)
      .map((x) => ytTrack(x, "youtube"));
  }
}
export class YouTubeMusicProvider extends YouTubeProvider {
  override name: MusicTrack["provider"] = "youtube_music";
  override supportsUrl(u: URL) {
    return u.hostname === "music.youtube.com";
  }
  override async search(query: string, limit: number) {
    const data = await ytdlpJson(
      `ytsearch${Math.min(MUSIC_SEARCH_LIMIT, Math.max(1, limit))}:${query} music`,
    );

    return (data.entries || [])
      .slice(0, limit)
      .filter(Boolean)
      .map((x) => ytTrack(x, "youtube_music"));
  }
  override async resolve(u: URL) {
    return ytTrack(await ytdlpJson(ytUrl(u)), "youtube_music");
  }
  override async getPlaylist(u: URL, limit: number) {
    return (await super.getPlaylist(u, limit)).map((x: MusicTrack) => ({
      ...x,
      provider: "youtube_music" as const,
      url: x.url.replace("www.youtube.com", "music.youtube.com"),
    }));
  }
}
export class SpotifyProvider implements MusicProvider {
  name: MusicTrack["provider"] = "spotify";
  private token = "";
  private expires = 0;
  supportsUrl(u: URL) {
    return u.hostname === "open.spotify.com";
  }
  private async accessToken() {
    if (this.token && Date.now() < this.expires) return this.token;

    const id = environment.SPOTIFY_CLIENT_ID,
      secret = environment.SPOTIFY_CLIENT_SECRET;
    if (!id || !secret) throw new Error("Credenciais Spotify não configuradas");

    const response = await fetch("https://accounts.spotify.com/api/token", {
      method: "POST",
      headers: {
        Authorization: `Basic ${Buffer.from(`${id}:${secret}`).toString("base64")}`,
        "Content-Type": "application/x-www-form-urlencoded",
      },
      body: "grant_type=client_credentials",
      signal: AbortSignal.timeout(timeout()),
    });
    if (!response.ok) throw new Error(`Spotify token: HTTP ${response.status}`);

    const data = (await response.json()) as { access_token: string; expires_in: number };
    this.token = data.access_token;
    this.expires = Date.now() + Math.max(0, data.expires_in - 60) * 1000;

    return this.token;
  }
  private async get(path: string) {
    const response = await fetch(`https://api.spotify.com/v1/${path}`, {
      headers: { Authorization: `Bearer ${await this.accessToken()}` },
      signal: AbortSignal.timeout(timeout()),
    });
    if (!response.ok) throw new Error(`Spotify: HTTP ${response.status}`);

    return response.json() as Promise<SpotifyResponse>;
  }
  private track(x: SpotifyTrack): MusicTrack {
    return {
      provider: "spotify",
      providerId: String(x.id),
      title: String(x.name),
      artist: (x.artists || []).map((a) => a.name).join(", "),
      album: x.album?.name || null,
      durationMs: x.duration_ms || null,
      thumbnail: x.album?.images?.[0]?.url || null,
      url: x.external_urls?.spotify || `https://open.spotify.com/track/${x.id}`,
      playable: false,
      type: "track",
    };
  }
  async search(query: string, limit: number) {
    const data = await this.get(
      `search?q=${encodeURIComponent(query)}&type=track&limit=${Math.min(limit, MUSIC_SEARCH_LIMIT)}&market=${encodeURIComponent(settings.spotifyMarket)}`,
    );

    return (data.tracks?.items || []).map((x) => this.track(x));
  }
  async resolve(u: URL) {
    const [, kind, id] = u.pathname.split("/");
    if (kind !== "track" || !id || !/^[A-Za-z0-9]{22}$/.test(id))
      throw new Error("Link Spotify inválido");

    return this.track(await this.get(`tracks/${id}`));
  }
  async getPlaylist(u: URL, limit: number) {
    const [, kind, id] = u.pathname.split("/");
    if (!["playlist", "album"].includes(kind) || !id || !/^[A-Za-z0-9]{22}$/.test(id))
      throw new Error("Playlist ou álbum Spotify inválido");
    if (kind === "album") {
      const data = await this.get(`albums/${id}`);

      return (data.tracks?.items || [])
        .slice(0, limit)
        .map((x) => this.track({ ...x, album: { name: data.name, images: data.images } }));
    }

    const data = await this.get(`playlists/${id}/items?limit=${Math.min(limit, 50)}`);

    return (data.items || [])
      .map((x) => x.item || x.track)
      .filter((x) => x?.type === "track")
      .filter((x): x is SpotifyTrack => Boolean(x))
      .map((x) => this.track(x));
  }
}
export const musicProviders = [
  new YouTubeProvider(),
  new YouTubeMusicProvider(),
  new SpotifyProvider(),
];

export function isMusicProviderEnabled(name: MusicTrack["provider"]) {
  return (
    {
      youtube: settings.youtubeEnabled,
      youtube_music: settings.youtubeMusicEnabled,
      spotify: settings.spotifyEnabled,
    }[name] &&
    (name !== "spotify" ||
      Boolean(environment.SPOTIFY_CLIENT_ID && environment.SPOTIFY_CLIENT_SECRET))
  );
}

const searchCache = new Map<string, { expires: number; tracks: MusicTrack[] }>();
export async function musicSearch(
  input: string,
  provider = "all",
  limit = MUSIC_SEARCH_LIMIT,
): Promise<MusicTrack[]> {
  if (!settings.musicEnabled) throw new Error("Music Player desativado");
  if (!input.trim() || input.length > 300) throw new Error("Busca inválida");

  const url = classifyMusicInput(input.trim());
  if (url) {
    const p = musicProviders.find((x) => x.supportsUrl(url) && isMusicProviderEnabled(x.name));
    if (!p) throw new Error("Provedor não suportado");

    return [await p.resolve(url)];
  }

  const key = `${provider}:${limit}:${settings.youtubeEnabled}:${settings.youtubeMusicEnabled}:${settings.spotifyEnabled}:${settings.spotifyMarket}:${input.trim().toLowerCase()}`;
  const cached = searchCache.get(key);
  if (cached && cached.expires > Date.now()) return cached.tracks;

  const enabled = musicProviders.filter(
    (p) => (provider === "all" || provider === p.name) && isMusicProviderEnabled(p.name),
  );
  const results = await Promise.allSettled(enabled.map((p) => p.search(input, limit)));
  const tracks = results.flatMap((r) => (r.status === "fulfilled" ? r.value : []));
  if (!tracks.length && results.some((r) => r.status === "rejected"))
    throw (results.find((r) => r.status === "rejected") as PromiseRejectedResult).reason;

  const selected = tracks.slice(0, limit);
  if (searchCache.size > 100) searchCache.delete(searchCache.keys().next().value!);
  searchCache.set(key, { expires: Date.now() + 60_000, tracks: selected });

  return selected;
}
