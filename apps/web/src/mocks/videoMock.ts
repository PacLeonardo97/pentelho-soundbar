import type { TorrentFileItem, TorrentMetadata } from "@soundbot/shared";

import {
  isYouTubeUrl,
  paginateVideos,
  parseMagnetLink,
  validateVideoUpload,
} from "../lib/video-validation";
import type { VideoHistoryItem, VideoItem, VideoQueueItem, VideoStatus } from "../types/video";

type MockEvent = { type: string; payload: unknown };
export const VIDEO_MOCK_EVENT = "soundbot:video-mock";

export function createVideoMock(emit: (event: MockEvent) => void = () => {}) {
  let counter = 10;
  const library: VideoItem[] = [
    {
      id: "1",
      provider: "local",
      title: "Trailer de exemplo",
      description: "Vídeo de demonstração",
      duration: 120,
      width: 1280,
      height: 720,
      fps: 30,
      sizeBytes: 24000000,
    },
    {
      id: "2",
      provider: "local",
      title: "Clipe da call",
      description: "Vídeo de demonstração",
      duration: 210,
      width: 1920,
      height: 1080,
      fps: 30,
      sizeBytes: 48000000,
    },
    {
      id: "3",
      provider: "local",
      title: "Abertura",
      description: "Vídeo de demonstração",
      duration: 45,
      width: 1280,
      height: 720,
      fps: 30,
      sizeBytes: 9000000,
    },
  ];
  let queue: VideoQueueItem[] = [];
  const history: VideoHistoryItem[] = [];
  const torrentResolutions = new Map<
    string,
    {
      infoHash: string;
      name: string;
      totalBytes: number;
      peers: number;
      files: TorrentFileItem[];
      declaredOnly?: boolean;
    }
  >();
  const torrentSources = new Map<string, VideoItem>();
  let previous: VideoItem | null = null;
  let status: VideoStatus = {
    state: "idle",
    currentVideo: null,
    position: 0,
    duration: null,
    volume: 50,
    viewers: null,
    resolution: "1280×720",
    fps: 30,
    bitrateKbps: 2000,
    seekable: false,
    repeat: "off",
    simulation: true,
  };
  const nextId = () => String(++counter);
  const publish = (type: string, payload: unknown) =>
    emit({ type, payload: structuredClone(payload) });
  const publishQueue = () => publish("video:queue", { updated: true });
  const publishStatus = () => publish("video:state", status);

  function finish(result: VideoHistoryItem["status"]) {
    const entry = history.find((item) => item.status === "playing");
    if (entry) entry.status = result;
    publish("video:ended", { updated: true });
  }

  function start(video: VideoItem) {
    if (status.currentVideo) {
      previous = status.currentVideo;
      finish("stopped");
    }

    status = {
      ...status,
      state: "playing",
      currentVideo: video,
      position: 0,
      duration: video.duration ?? null,
      seekable: Boolean(video.duration),
      error: undefined,
    };
    history.unshift({
      id: nextId(),
      video,
      playedAt: new Date().toISOString(),
      status: "playing",
      requestedBy: "admin (mock)",
    });
    publishStatus();
    publish("video:started", status);

    return status;
  }

  function resolveTorrentItem(body: Record<string, unknown>): VideoItem {
    if (typeof body["videoId"] === "string") {
      const stored = torrentSources.get(body["videoId"]);
      if (!stored) throw new Error("Referência de torrent não encontrada (HTTP 404)");

      return stored;
    }

    const resolutionId = String(body["resolutionId"] ?? "");
    const fileIndex = Number(body["fileIndex"]);
    const resolved = torrentResolutions.get(resolutionId);
    if (!resolved)
      throw new Error("Resolução expirada; busque as informações novamente (HTTP 410)");

    if (resolved.declaredOnly && (body["fileIndex"] === undefined || fileIndex === -1)) {
      const video: VideoItem = {
        id: `torrent-${nextId()}`,
        provider: "torrent",
        sourceUrl: `magnet:?xt=urn:btih:${resolved.infoHash}`,
        title: String(body["title"] ?? "").trim() || resolved.name || resolved.infoHash,
        description: String(body["description"] ?? "").trim(),
        duration: 0,
        sizeBytes: resolved.totalBytes,
        createdAt: new Date().toISOString(),
        torrent: {
          infoHash: resolved.infoHash,
          fileIndex: -1,
          fileName: "",
          metadataResolved: false,
        },
      };
      torrentSources.set(video.id, video);

      return video;
    }

    const file = resolved.files.find((entry) => entry.index === fileIndex);
    if (!file) throw new Error("Selecione um arquivo de vídeo válido (HTTP 400)");

    const video: VideoItem = {
      id: `torrent-${nextId()}`,
      provider: "torrent",
      sourceUrl: `magnet:?xt=urn:btih:${resolved.infoHash}`,
      title: String(body["title"] ?? "").trim() || file.name,
      description: String(body["description"] ?? "").trim(),
      duration: 0,
      sizeBytes: file.sizeBytes,
      createdAt: new Date().toISOString(),
      torrent: {
        infoHash: resolved.infoHash,
        fileIndex: file.index,
        fileName: file.path,
        metadataResolved: true,
      },
    };
    torrentSources.set(video.id, video);

    return video;
  }

  function resolve(body: Record<string, unknown>): VideoItem {
    if (body["provider"] === "local") {
      const found = library.find((video) => video.id === body["videoId"]);
      if (!found) throw new Error("Vídeo não encontrado (HTTP 404)");

      return found;
    }

    if (body["provider"] === "torrent") return resolveTorrentItem(body);

    const sourceUrl = String(body["sourceUrl"] ?? "");
    if (!isYouTubeUrl(sourceUrl)) throw new Error("Informe uma URL válida do YouTube (HTTP 400)");

    return {
      id: sourceUrl,
      provider: "youtube",
      title: "Vídeo do YouTube (mock)",
      sourceUrl,
      duration: 180,
    };
  }

  function resolveTorrent(url: URL, body: Record<string, unknown>): TorrentMetadata {
    const magnet = String(body["magnet"] ?? "").trim();
    const parsed = parseMagnetLink(magnet);
    if (!parsed) throw new Error("Magnet Link inválido (HTTP 400)");

    const infoHash = parsed.infoHash;
    const resolutionId = `00000000-0000-4000-8000-${String(++counter).padStart(12, "0")}`;
    const files: TorrentFileItem[] = [
      { index: 0, name: "demo-video.mp4", path: "demo/demo-video.mp4", sizeBytes: 128_000_000 },
      { index: 1, name: "extras.mkv", path: "demo/extras.mkv", sizeBytes: 42_000_000 },
    ];
    const entry = {
      infoHash,
      name: parsed.name ?? "Torrent de demonstração (mock)",
      totalBytes: files.reduce((sum, file) => sum + file.sizeBytes, 0),
      peers: 4,
      files,
    };
    torrentResolutions.set(resolutionId, entry);

    return {
      resolutionId,
      infoHash: entry.infoHash,
      name: entry.name,
      totalBytes: entry.totalBytes,
      peers: entry.peers,
      metadataStatus: "verified",
      declaredOnly: false,
      files: paginateVideos(files, url.searchParams),
    };
  }

  function advance() {
    const current = status.currentVideo;
    if (current) {
      previous = current;
      finish("completed");
    }

    const entry = queue.shift();
    status = {
      ...status,
      currentVideo: null,
      state: "idle",
      position: 0,
      duration: null,
      seekable: false,
    };
    if (entry) start(entry.video);
    else publishStatus();
    publishQueue();

    return status;
  }

  function tick() {
    if (status.state !== "playing") return;
    status.position += 1;
    if (status.duration && status.position >= status.duration) {
      if (status.repeat === "one") status.position = 0;
      else {
        if (status.repeat === "all" && status.currentVideo)
          queue.push({ id: nextId(), video: status.currentVideo });
        advance();
      }
    }

    publish("video:progress", {
      videoId: status.currentVideo?.id,
      position: status.position,
      duration: status.duration,
    });
  }

  function handleGet(url: URL) {
    const route = url.pathname;
    if (route === "/videos/player") return status;
    if (route === "/videos/queue") return paginateVideos(queue, url.searchParams);
    if (route === "/videos/history") return paginateVideos(history, url.searchParams);

    const torrentFiles = /^\/videos\/torrent\/resolutions\/([^/]+)\/files$/.exec(route);
    if (torrentFiles) {
      const resolved = torrentResolutions.get(torrentFiles[1]!);
      if (!resolved)
        throw new Error("Resolução expirada; busque as informações novamente (HTTP 410)");

      return paginateVideos(resolved.files, url.searchParams);
    }

    if (route === "/videos") {
      const query = (url.searchParams.get("q") ?? "").toLocaleLowerCase();

      return paginateVideos(
        library.filter((item) => item.title.toLocaleLowerCase().includes(query)),
        url.searchParams,
      );
    }

    if (route === "/videos/search") {
      const query = (url.searchParams.get("q") ?? "").trim();
      const provider = url.searchParams.get("provider");
      if (provider !== "local" && provider !== "youtube")
        throw new Error("Provider inválido (HTTP 400)");

      const results =
        provider === "local"
          ? library.filter((item) =>
              item.title.toLocaleLowerCase().includes(query.toLocaleLowerCase()),
            )
          : Array.from({ length: 8 }, (_, i): VideoItem => ({
              id: `youtube-${i}`,
              provider: "youtube",
              title: `${query} · exemplo ${i + 1}`,
              channel: "Canal de demonstração",
              description: "Resultado isolado de desenvolvimento.",
              duration: 180 + i * 30,
              sourceUrl: `https://www.youtube.com/watch?v=mock${i}`,
            }));

      return paginateVideos(results, url.searchParams);
    }

    const item = library.find((video) => route === `/videos/${video.id}`);
    if (item) return item;
    throw new Error(`Vídeo não encontrado: GET ${route} (HTTP 404)`);
  }

  function handleUpload(input?: unknown) {
    if (!(input instanceof FormData)) throw new Error("Envie um arquivo de vídeo (HTTP 400)");

    const file = input.get("file");
    if (!(file instanceof File)) throw new Error("Arquivo inválido (HTTP 400)");
    validateVideoUpload(file);

    const video: VideoItem = {
      id: nextId(),
      provider: "local",
      title: String(input.get("title") || file.name.replace(/\.[^.]+$/, "")),
      sizeBytes: file.size,
      createdAt: new Date().toISOString(),
      description: String(input.get("description") || ""),
    };
    library.unshift(video);
    publish("video:library:updated", { updated: true });

    return video;
  }

  function handleQueue(method: string, route: string, body: Record<string, unknown>) {
    if (method === "POST") {
      const entry: VideoQueueItem = { id: nextId(), video: resolve(body) };
      queue.push(entry);
      publishQueue();

      return entry;
    }

    if (method === "PATCH") {
      const ids = body["ids"];
      if (
        !Array.isArray(ids) ||
        ids.length !== queue.length ||
        new Set(ids).size !== queue.length ||
        ids.some((id) => !queue.some((item) => item.id === id))
      )
        throw new Error("Ordem inválida (HTTP 400)");
      queue.sort((a, b) => ids.indexOf(a.id) - ids.indexOf(b.id));
      publishQueue();

      return { ok: true };
    }

    queue =
      route === "/videos/queue" ? [] : queue.filter((item) => route !== `/videos/queue/${item.id}`);
    publishQueue();

    return { ok: true };
  }

  function shuffleQueue() {
    for (let i = queue.length - 1; i > 0; i -= 1) {
      const j = Math.floor(Math.random() * (i + 1));
      const a = queue[i];
      const b = queue[j];
      if (a && b) {
        queue[i] = b;
        queue[j] = a;
      }
    }

    publishQueue();
  }

  function seekPlayer(body: Record<string, unknown>) {
    const position = Number(body["position"]);
    if (
      !status.seekable ||
      !Number.isFinite(position) ||
      position < 0 ||
      position > (status.duration ?? 0)
    )
      throw new Error("Posição inválida ou seek indisponível (HTTP 400)");
    status.position = position;
  }

  function setPlayerVolume(body: Record<string, unknown>) {
    const volume = Number(body["volume"]);
    if (!Number.isFinite(volume) || volume < 0 || volume > 100)
      throw new Error("Volume inválido (HTTP 400)");
    status.volume = volume;
  }

  function setPlayerRepeat(body: Record<string, unknown>) {
    const repeat = body["repeat"];
    if (repeat !== "off" && repeat !== "one" && repeat !== "all")
      throw new Error("Repetição inválida (HTTP 400)");
    status.repeat = repeat;
  }

  function handlePlayer(action: string, body: Record<string, unknown>) {
    if (action === "play") {
      if (status.currentVideo)
        throw new Error("Pare o vídeo atual antes de iniciar outro (HTTP 409)");

      return start(resolve(body));
    }

    if (action === "next") return advance();
    if (action === "previous") {
      if (previous) return start(previous);
      status.position = 0;
      publishStatus();

      return status;
    }

    if (action === "pause" || action === "resume") {
      if (!status.currentVideo) throw new Error("Nenhum vídeo em reprodução (HTTP 409)");
      status.state = action === "pause" ? "paused" : "playing";
    } else if (action === "stop") {
      finish("stopped");
      previous = status.currentVideo;
      status = {
        ...status,
        state: "idle",
        currentVideo: null,
        position: 0,
        duration: null,
        seekable: false,
      };
    } else if (action === "seek") seekPlayer(body);
    else if (action === "volume") setPlayerVolume(body);
    else if (action === "repeat") setPlayerRepeat(body);
    else if (action === "shuffle") shuffleQueue();
    else throw new Error("Controle não encontrado (HTTP 404)");
    publishStatus();

    return status;
  }

  function handleLibrary(method: string, route: string, body: Record<string, unknown>) {
    const index = library.findIndex((item) => route === `/videos/${item.id}`);
    const item = library[index];
    if (!item) throw new Error(`Vídeo não encontrado: ${method} ${route} (HTTP 404)`);
    if (method === "PATCH") {
      const title = String(body["title"] ?? item.title).trim();
      if (!title) throw new Error("Informe o título (HTTP 400)");
      item.title = title;
      item.description = String(body["description"] ?? item.description ?? "");
      publish("video:library:updated", { updated: true });

      return item;
    }

    if (status.currentVideo?.id === item.id || queue.some((entry) => entry.video.id === item.id))
      throw new Error("Vídeo em uso. Remova da fila ou pare a reprodução (HTTP 409)");
    library.splice(index, 1);
    publish("video:library:updated", { updated: true });

    return { ok: true };
  }

  function handle(path: string, method: string, input?: unknown): unknown {
    const url = new URL(path, "http://mock.local");
    const body = (input ?? {}) as Record<string, unknown>;
    const route = url.pathname;
    if (method === "GET") return handleGet(url);
    if (method === "POST" && route === "/videos/upload") return handleUpload(input);
    if (method === "POST" && route === "/videos/torrent/resolve") return resolveTorrent(url, body);
    if (route === "/videos/queue" || route.startsWith("/videos/queue/"))
      return handleQueue(method, route, body);
    if (method === "POST" && route.startsWith("/videos/player/"))
      return handlePlayer(route.split("/").pop() ?? "", body);
    if ((method === "PATCH" || method === "DELETE") && route.startsWith("/videos/"))
      return handleLibrary(method, route, body);

    throw new Error(`Vídeo não encontrado: ${method} ${route} (HTTP 404)`);
  }

  return { handle, tick };
}

export const videoMock = createVideoMock((event) => {
  if (typeof window !== "undefined")
    window.dispatchEvent(new CustomEvent(VIDEO_MOCK_EVENT, { detail: event }));
});
