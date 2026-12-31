/**
 * Backend falso usado apenas quando DEBUG=true e o backend real não responde.
 * Mantém estado em memória durante a sessão do navegador.
 */
import type { Command, Sound, UnifiedQueueItem } from "@soundbot/shared";

import { paginateVideos } from "../lib/video-validation";
import type { AutoChannelSettings, AutoChannelStatus } from "../types/autoChannel";
import type { MusicTrack, PlaybackStatus, Playlist, QueueItem } from "../types/music";
import type { VideoQueueItem } from "../types/video";
import { nowPlayingMock } from "./nowPlayingMock";
import { videoMock } from "./videoMock";
import { voiceTriggerMock } from "./voiceTriggerMock";

let videoMockActive = false;

const now = () => new Date().toISOString();
const delay = (ms = 150) => new Promise((r) => setTimeout(r, ms));
const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));

function sound(id: number, name: string, duration_ms: number, volume = 50): Sound {
  return {
    id,
    name,
    original_filename: `${name}.mp3`,
    stored_filename: `${id}.mp3`,
    file_path: `/app/apps/server/data/sounds/${id}.mp3`,
    mime_type: "audio/mpeg",
    size_bytes: 120_000 + id * 3_000,
    duration_ms,
    volume,
    created_at: now(),
    updated_at: now(),
  };
}

const db = {
  logged: false,
  bot: { connected: true, channelId: "Laaal" as string | null, error: null as string | null },
  channels: [
    { id: "Laaal", name: "Laaal" },
    { id: "Geral", name: "Geral" },
    { id: "AFK", name: "AFK" },
  ],
  users: [
    { id: "u1", name: "Leonardo", channelId: "Laaal" },
    { id: "u2", name: "Marina", channelId: "Laaal" },
    { id: "u3", name: "Caio", channelId: "Geral" },
  ],
  sounds: [sound(1, "Buzina", 1800, 60), sound(2, "Risada", 3200), sound(3, "Tambor", 2400, 40)],
  commands: [] as Command[],
  settings: {
    botName: "Soundboard Bot",
    host: "teamspeak-server",
    port: 9987,
    channel: "Laaal",
    prefix: "!pentelho",
    volume: 50,
    musicVolume: 20,
    maxUploadMb: 20,
    maxDurationSeconds: 300,
    ttsEnabled: false,
    ttsProvider: "",
    ttsLanguage: "pt-BR",
    musicEnabled: true,
    youtubeEnabled: true,
    youtubeMusicEnabled: true,
    spotifyEnabled: false,
    spotifyMarket: "BR",
    torrentEnabled: false,
    videoEnabled: false,
    videoLocalEnabled: true,
    videoYoutubeEnabled: true,
    videoMaxStorageSizeGb: 50,
    debugMock: true,
  },
  history: [] as {
    id: number;
    kind: string;
    title: string;
    artist: string | null;
    requested_by: string;
    requested_name: string | null;
    source: string;
    status: string;
    error_message: string | null;
    played_at: string;
    command_name: string | null;
  }[],
  queue: [] as QueueItem[],
  status: {
    current: null,
    progressMs: 0,
    musicVolume: 20,
    paused: false,
    repeat: "off",
  } as PlaybackStatus,
  tracks: [] as (MusicTrack & { id: number })[],
  favorites: [] as number[],
  playlists: [{ id: 1, name: "Favoritas da call" }] as Playlist[],
  playlistTracks: { 1: [] as number[] } as Record<number, number[]>,
  nextId: 100,
  auto: {
    enabled: true,
    idleTimeoutSeconds: 300,
    joinDelaySeconds: 30,
    pollIntervalSeconds: 5,
    disconnectWhenEmpty: true,
    selectionStrategy: "most_users",
    ignoredChannels: ["AFK"],
    ignoredUids: [],
    resumePlaybackOnReconnect: false,
  } as AutoChannelSettings,
  autoReason: "Usuários presentes no canal" as string | null,
  manualDisconnect: false,
};

function autoStatus(): AutoChannelStatus {
  const a = db.auto,
    ch = db.bot.channelId;
  const channelUsers = db.users.filter((u) => u.channelId === ch).length;
  const counts = db.channels
    .filter((c) => c.id !== ch && !a.ignoredChannels.includes(c.name))
    .map((c) => ({ c, n: db.users.filter((u) => u.channelId === c.id).length }))
    .filter((x) => x.n > 0)
    .sort((x, y) => y.n - x.n || x.c.name.localeCompare(y.c.name));
  const at = (s: number) => new Date(Date.now() + s * 1000).toISOString();
  const state: AutoChannelStatus["state"] = !a.enabled
    ? "DISABLED"
    : db.manualDisconnect
      ? "MANUALLY_DISCONNECTED"
      : !db.bot.connected
        ? "WAITING_FOR_USERS"
        : channelUsers === 0
          ? "WAITING_IDLE_TIMEOUT"
          : "CONNECTED";
  const idle = state === "WAITING_IDLE_TIMEOUT";

  return {
    enabled: a.enabled,
    state,
    channelId: ch,
    channelName: ch,
    channelUsers,
    serverUsers: db.users.length,
    channelChangeAt: idle && counts.length ? at(a.idleTimeoutSeconds) : null,
    disconnectAt: idle && !counts.length && a.disconnectWhenEmpty ? at(a.idleTimeoutSeconds) : null,
    reconnectAt: null,
    nextTarget: idle ? (counts[0]?.c.name ?? null) : null,
    lastReason: db.autoReason,
  };
}

db.commands = [
  {
    id: 1,
    name: "buzina",
    description: "",
    trigger: "buzina",
    sound_id: 1,
    enabled: 1,
    cooldown_seconds: 3,
    permission: "everyone",
    created_at: now(),
    updated_at: now(),
  },
  {
    id: 2,
    name: "risada",
    description: "",
    trigger: "risada",
    sound_id: 2,
    enabled: 0,
    cooldown_seconds: 5,
    permission: "everyone",
    created_at: now(),
    updated_at: now(),
  },
];
db.history = [
  {
    id: 1,
    kind: "sound",
    title: "Buzina",
    artist: null,
    requested_by: "Leonardo",
    requested_name: "Leonardo",
    source: "teamspeak",
    status: "completed",
    error_message: null,
    played_at: "2026-11-29T08:10:00Z",
    command_name: "buzina",
  },
  {
    id: 2,
    kind: "music",
    title: "Musica de exemplo",
    artist: "Artista Mock",
    requested_by: "admin",
    requested_name: null,
    source: "web",
    status: "completed",
    error_message: null,
    played_at: "2026-11-29T08:02:00Z",
    command_name: null,
  },
  {
    id: 3,
    kind: "sound",
    title: "Tambor",
    artist: null,
    requested_by: "Caio",
    requested_name: "Caio",
    source: "teamspeak",
    status: "error",
    error_message: "Bot desconectado",
    played_at: "2026-11-29T07:55:00Z",
    command_name: "tambor",
  },
];

db.history.push(
  ...Array.from({ length: 24 }, (_, index) => ({
    id: 100 + index,
    kind: index % 2 ? "music" : "sound",
    title: index % 2 ? `Faixa mock ${index}` : `Efeito mock ${index}`,
    artist: index % 2 ? "Artista Mock" : null,
    requested_by: index % 3 ? "admin" : "Caio",
    requested_name: index % 3 ? null : "Caio",
    source: index % 3 ? "web" : "teamspeak",
    status: index % 7 === 0 ? "error" : "completed",
    error_message: index % 7 === 0 ? "Falha simulada" : null,
    played_at: new Date(Date.UTC(2026, 10, 28, 23, 59 - index)).toISOString(),
    command_name: null,
  })),
);

db.history.unshift({
  id: 4,
  kind: "video",
  title: "Trailer de exemplo",
  artist: null,
  requested_by: "admin",
  requested_name: "admin",
  source: "web",
  status: "completed",
  error_message: null,
  played_at: "2026-11-29T08:20:00Z",
  command_name: null,
});

const id = () => ++db.nextId;
const fail = (msg: string): never => {
  throw new Error(msg);
};

function track(query: string, i: number, provider: MusicTrack["provider"]): MusicTrack {
  const providerId = `${provider}-${query.replace(/\W+/g, "-")}-${i}`;

  return {
    provider,
    providerId,
    title: `${query} (resultado ${i + 1})`,
    artist: `Artista ${i + 1}`,
    album: null,
    durationMs: 150_000 + i * 20_000,
    thumbnail: null,
    url: `https://mock.local/${providerId}`,
    playable: provider !== "spotify",
  };
}

function resolve(url: string) {
  let t = db.tracks.find((x) => x.url === url);
  if (!t) {
    const name = decodeURIComponent(url.split("/").pop() || "Faixa").replace(/-/g, " ");
    t = {
      provider: "youtube",
      providerId: name,
      title: name,
      artist: "Artista Mock",
      album: null,
      durationMs: 180_000,
      thumbnail: null,
      url,
      playable: true,
      id: id(),
    };
    db.tracks.push(t);
  }

  return t;
}

function enqueue(title: string, soundId: number, musicId?: number) {
  const item: QueueItem = { id: String(id()), soundId, musicId, title };
  if (!db.status.current) {
    db.status.current = item;
    db.status.progressMs = 0;
    db.status.paused = false;
  } else db.queue.push(item);
  db.history.unshift({
    id: id(),
    kind: musicId ? "music" : "sound",
    title,
    artist: musicId ? "Artista Mock" : null,
    requested_by: "admin",
    requested_name: null,
    source: "web",
    status: "playing",
    error_message: null,
    played_at: new Date().toLocaleString("pt-BR"),
    command_name: null,
  });

  return item;
}

function next() {
  db.status.current = db.queue.shift() ?? null;
  db.status.progressMs = 0;
  db.status.paused = false;
}

// Simula o andamento da música atual.
setInterval(() => {
  if (db.status.current && !db.status.paused) db.status.progressMs += 1000;
  if (videoMockActive) videoMock.tick();
}, 1000);

type MockBody = Sound &
  Omit<Command, "enabled"> &
  AutoChannelSettings & {
    username: string;
    password: string;
    channelId: string;
    url: string;
    trackId: number;
    positionMs: number;
    soundId: number;
    ids?: string[];
  };
function unifiedMockQueue(): UnifiedQueueItem[] {
  const audioItems: UnifiedQueueItem[] = db.queue.map((item) => ({
    id: item.id,
    kind: item.musicId ? "music" : "sound",
    title: item.title,
    provider: item.musicId ? "youtube" : "soundboard",
    durationMs: null,
    requestedBy: "admin",
    source: "web",
    soundId: item.soundId,
    ...(item.musicId ? { musicId: item.musicId } : {}),
  }));
  const videoPage = videoMock.handle("/videos/queue?page=1&limit=100", "GET") as {
    data: VideoQueueItem[];
  };
  const videoItems: UnifiedQueueItem[] = videoPage.data.map((entry) => ({
    id: entry.id,
    kind: "video",
    title: entry.video.title,
    provider: entry.video.provider,
    durationMs: entry.video.duration ? entry.video.duration * 1000 : null,
    sizeBytes: entry.video.sizeBytes,
    requestedBy: "admin",
    source: "web",
    soundId: 0,
    video: entry.video as UnifiedQueueItem["video"],
  }));

  return [...audioItems, ...videoItems];
}

function handle(path: string, method: string, body: MockBody): unknown {
  const [pathname, qs] = path.split("?");
  const q = new URLSearchParams(qs);
  if (pathname === "/queue") {
    if (method === "GET") return paginateVideos(unifiedMockQueue(), q);
    if (method === "DELETE") {
      db.queue = [];
      videoMock.handle("/videos/queue", "DELETE");

      return { ok: true };
    }
  }

  if (pathname === "/queue/reorder" && method === "PATCH") {
    const ids = Array.isArray(body?.ids) ? body.ids : [];
    const audioOrder = ids.filter((entry) => db.queue.some((item) => item.id === entry));
    db.queue.sort((a, b) => audioOrder.indexOf(a.id) - audioOrder.indexOf(b.id));

    const videoOrder = ids.filter((entry) => !audioOrder.includes(entry));
    if (videoOrder.length) videoMock.handle("/videos/queue/reorder", "PATCH", { ids: videoOrder });

    return { ok: true };
  }

  if (pathname === "/queue/shuffle" && method === "POST") {
    db.queue.sort(() => Math.random() - 0.5);
    videoMock.handle("/videos/player/shuffle", "POST");

    return { ok: true };
  }

  if (pathname.startsWith("/queue/") && method === "DELETE") {
    const targetId = decodeURIComponent(pathname.slice("/queue/".length));
    db.queue = db.queue.filter((item) => item.id !== targetId);
    videoMock.handle(`/videos/queue/${encodeURIComponent(targetId)}`, "DELETE");

    return { ok: true };
  }

  const seg = pathname.split("/").filter(Boolean);
  const key = `${method} /${seg.map((s) => (/^\d+$/.test(s) ? ":id" : s)).join("/")}`;
  const num = Number(seg.find((s) => /^\d+$/.test(s)));

  const handlers: Record<string, () => unknown> = {
    "GET /auth/me": () => {
      return db.logged ? { username: "admin" } : fail("Não autenticado");
    },
    "POST /auth/login": () => {
      if (!body?.username || !body?.password) fail("Informe usuário e senha");
      db.logged = true;

      return { ok: true };
    },
    "POST /auth/logout": () => {
      db.logged = false;

      return { ok: true };
    },
    "GET /bot/status": () => {
      return db.bot;
    },
    "POST /bot/connect": () => {
      db.manualDisconnect = false;
      db.bot.connected = true;
      db.bot.channelId ??= "Laaal";

      return { ok: true };
    },
    "POST /bot/disconnect": () => {
      db.manualDisconnect = true;
      db.autoReason = "Desconexão manual";
      db.bot.connected = false;
      db.bot.channelId = null;

      return { ok: true };
    },
    "POST /bot/reconnect": () => {
      db.bot.connected = true;
      db.bot.channelId ??= "Laaal";

      return { ok: true };
    },
    "POST /bot/join": () => {
      db.bot.channelId = body.channelId;
      db.bot.connected = true;

      return { ok: true };
    },
    "GET /teamspeak/channels": () => {
      return db.channels;
    },
    "GET /teamspeak/users": () => {
      return db.users;
    },
    "GET /settings": () => {
      return { ...db.settings, musicVolume: db.status.musicVolume };
    },
    "PATCH /settings": () => {
      const patch = body as unknown as Partial<typeof db.settings>;
      Object.assign(db.settings, patch);
      if (typeof patch.musicVolume === "number") db.status.musicVolume = patch.musicVolume;

      return { ...db.settings, musicVolume: db.status.musicVolume };
    },
    "GET /auto-channel/settings": () => {
      return db.auto;
    },
    "PATCH /auto-channel/settings": () => {
      db.auto = { ...db.auto, ...body };
      if (db.auto.enabled) db.manualDisconnect = false;

      return db.auto;
    },
    "GET /auto-channel/status": () => {
      return autoStatus();
    },
    "GET /history": () => {
      const page = Number(q.get("page") ?? 1),
        limit = Number(q.get("limit") ?? 20);
      if (
        !Number.isSafeInteger(page) ||
        page < 1 ||
        !Number.isSafeInteger(limit) ||
        limit < 1 ||
        limit > 100
      )
        return fail("Paginação inválida");

      const history = db.history.filter((item) => !q.get("kind") || item.kind === q.get("kind"));
      const total = history.length,
        totalPages = Math.ceil(total / limit);

      return {
        data: history.slice((page - 1) * limit, page * limit).map((item) => ({
          ...item,
          entry_id: item.id,
          metadata: { artist: item.artist, command_name: item.command_name },
        })),
        meta: {
          page,
          limit,
          total,
          totalPages,
          hasNextPage: page < totalPages,
          hasPreviousPage: page > 1,
        },
      };
    },
    "GET /music/history": () => {
      return db.history.filter((h) => h.kind === "music");
    },
    "GET /sounds": () => {
      return db.sounds;
    },
    "POST /sounds": () => {
      if (!(body instanceof FormData)) return fail("Arquivo obrigatório");

      const file = body.get("file");
      if (!(file instanceof File)) return fail("Arquivo obrigatório");

      const name = String(body.get("name") ?? file.name.replace(/\.[^.]+$/, "")).trim();
      const volume = Number(body.get("volume") ?? 50);
      if (
        !name ||
        new TextEncoder().encode(name).length > 100 ||
        !Number.isInteger(volume) ||
        volume < 0 ||
        volume > 100
      ) {
        return fail("Nome ou volume inválido");
      }

      const created = { ...sound(id(), name, 2000, volume), size_bytes: file.size };
      db.sounds.push(created);

      return created;
    },
    "PATCH /sounds/:id": () => {
      {
        const s = db.sounds.find((x) => x.id === num) ?? fail("Som não encontrado");
        Object.assign(s, body, { updated_at: now() });

        return s;
      }
    },
    "DELETE /sounds/:id": () => {
      if (db.commands.some((c) => c.sound_id === num)) fail("Este som está em uso por um comando");
      db.sounds = db.sounds.filter((x) => x.id !== num);

      return { ok: true };
    },
    "GET /commands": () => {
      return db.commands;
    },
    "POST /commands": () => {
      {
        if (!body?.name) fail("Informe o nome do comando");

        const c: Command = {
          id: id(),
          description: "",
          trigger: body.name,
          enabled: 1,
          cooldown_seconds: 3,
          permission: "everyone",
          ...(body as unknown as Partial<Command>),
          name: body.name,
          sound_id: body.sound_id,
          created_at: now(),
          updated_at: now(),
        };
        db.commands.push(c);

        return c;
      }
    },
    "PATCH /commands/:id": () => {
      {
        const c = db.commands.find((x) => x.id === num) ?? fail("Comando não encontrado");
        Object.assign(c, body, {
          enabled: body.enabled === undefined ? c.enabled : Number(body.enabled),
          updated_at: now(),
        });

        return c;
      }
    },
    "DELETE /commands/:id": () => {
      db.commands = db.commands.filter((x) => x.id !== num);

      return { ok: true };
    },
    "POST /commands/:id/execute": () => {
      {
        const c = db.commands.find((x) => x.id === num) ?? fail("Comando não encontrado");
        const s = db.sounds.find((x) => x.id === c.sound_id);
        enqueue(s?.name ?? c.name, c.sound_id);

        return { ok: true };
      }
    },
    "GET /playback/status": () => {
      return db.status;
    },
    "GET /playback/queue": () => {
      return db.queue;
    },
    "POST /playback/play": () => {
      {
        const s = db.sounds.find((x) => x.id === Number(body?.soundId ?? body?.id)) ?? db.sounds[0];
        if (!s) fail("Som não encontrado");

        return enqueue(s.name, s.id);
      }
    },
    "POST /playback/stop": () => {
      db.queue = [];
      db.status.current = null;
      db.status.progressMs = 0;

      return { ok: true };
    },
    "POST /playback/skip": () => {
      next();

      return { ok: true };
    },
    "POST /playback/previous": () => {
      db.status.progressMs = 0;

      return { ok: true };
    },
    "POST /playback/pause": () => {
      db.status.paused = true;

      return { ok: true };
    },
    "POST /playback/resume": () => {
      db.status.paused = false;

      return { ok: true };
    },
    "POST /playback/shuffle": () => {
      db.queue.sort(() => Math.random() - 0.5);

      return { ok: true };
    },
    "POST /playback/repeat": () => {
      db.status.repeat =
        db.status.repeat === "off" ? "all" : db.status.repeat === "all" ? "one" : "off";

      return { ok: true };
    },
    "POST /playback/seek": () => {
      db.status.progressMs = Math.max(0, Number(body?.positionMs) || 0);

      return { ok: true };
    },
    "GET /music/search": () => {
      {
        const query = q.get("query") || "música";
        const p = q.get("provider") || "all";
        const providers: MusicTrack["provider"][] =
          p === "all" ? ["youtube", "youtube_music", "spotify"] : [p as MusicTrack["provider"]];

        return Array.from({ length: 6 }, (_, i) =>
          track(query, i, providers[i % providers.length]),
        );
      }
    },
    "POST /music/resolve": () => {
      return resolve(body.url);
    },
    "POST /music/queue": () => {
      {
        const t = resolve(body.url);

        return enqueue(t.title, 0, t.id);
      }
    },
    "POST /music/volume": () => {
      db.status.musicVolume = Number(body.volume);

      return { volume: db.status.musicVolume };
    },
    "GET /music/favorites": () => {
      return db.tracks.filter((t) => db.favorites.includes(t.id));
    },
    "POST /music/favorites": () => {
      if (!db.favorites.includes(body.trackId)) db.favorites.push(body.trackId);

      return { ok: true };
    },
    "DELETE /music/favorites/:id": () => {
      db.favorites = db.favorites.filter((x) => x !== num);

      return { ok: true };
    },
    "GET /music/playlists": () => {
      return db.playlists;
    },
    "POST /music/playlists": () => {
      {
        const p = { id: id(), name: String(body.name) };
        db.playlists.push(p);
        db.playlistTracks[p.id] = [];

        return p;
      }
    },
    "GET /music/playlists/:id": () => {
      {
        const playlist = db.playlists.find((x) => x.id === num) ?? fail("Playlist não encontrada");

        return {
          playlist,
          tracks: db.tracks.filter((t) => db.playlistTracks[num]?.includes(t.id)),
        };
      }
    },
    "POST /music/playlists/:id/tracks": () => {
      (db.playlistTracks[num] ??= []).push(body.trackId);

      return { ok: true };
    },
    "POST /music/import": () => {
      {
        const p = { id: id(), name: "Playlist importada" };
        db.playlists.push(p);

        const tracks = Array.from({ length: 4 }, (_, i) =>
          resolve(`https://mock.local/importada-${p.id}-${i + 1}`),
        );
        db.playlistTracks[p.id] = tracks.map((t) => t.id);

        return { playlist: p, tracks };
      }
    },
  };
  if (handlers[key]) return handlers[key]();

  return fail(`Mock não implementado: ${method} ${path}`);
}

export async function mockApi<T>(path: string, method = "GET", body?: unknown): Promise<T> {
  await delay();
  if (path.split("?")[0]?.startsWith("/now-playing")) {
    return (await nowPlayingMock.handle(path, method.toUpperCase())) as T;
  }

  if (path.split("?")[0]?.startsWith("/voice-triggers")) {
    return clone(voiceTriggerMock.handle(path, method.toUpperCase(), body)) as T;
  }

  if (path.split("?")[0]?.startsWith("/videos")) {
    videoMockActive = true;

    return clone(videoMock.handle(path, method.toUpperCase(), body)) as T;
  }

  if (path.split("?")[0] === "/overview" && method.toUpperCase() === "GET") {
    const emptyBody = {} as MockBody;
    const bot = handle("/bot/status", "GET", emptyBody) as Record<string, unknown>;
    const sounds = handle("/sounds", "GET", emptyBody) as unknown[];
    const commands = handle("/commands", "GET", emptyBody) as unknown[];
    const users = handle("/teamspeak/users", "GET", emptyBody) as unknown[];
    const channels = handle("/teamspeak/channels", "GET", emptyBody) as unknown[];
    const autoChannel = handle("/auto-channel/status", "GET", emptyBody) as Record<string, unknown>;
    const playback = handle("/playback/status", "GET", emptyBody) as Record<string, unknown>;
    const historyPage = handle("/history?page=1&limit=8", "GET", emptyBody) as { data: unknown[] };
    const video = videoMock.handle("/videos/player", "GET");

    return clone({
      bot,
      counts: {
        sounds: sounds.length,
        commands: commands.length,
        users: users.length,
        channels: channels.length,
      },
      autoChannel,
      playback,
      video,
      recentHistory: historyPage.data,
      generatedAt: new Date().toISOString(),
    }) as T;
  }

  return clone(handle(path, method.toUpperCase(), body as MockBody)) as T;
}
