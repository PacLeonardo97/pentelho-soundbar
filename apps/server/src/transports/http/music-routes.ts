import { randomUUID } from "node:crypto";

import { z } from "zod";

import {
  MUSIC_MAX_PLAYLIST_SIZE,
  MUSIC_MAX_QUEUE_SIZE,
  MUSIC_SEARCH_LIMIT,
} from "../../config/constants/music.constants.js";
import { settings } from "../../config/settings.js";
import { MusicRepository } from "../../modules/music/repositories/music-repository.js";
import { MusicLibraryService } from "../../modules/music/services/music-library-service.js";
import {
  classifyMusicInput,
  isMusicProviderEnabled,
  musicProviders,
  musicSearch,
} from "../../music.js";
import { id, saveMusicTrack, validate } from "../../shared/application.js";
import type { ApplicationContext } from "../../shared/application-context.js";
export function registerMusicRoutes({ app, db, playback, broadcast }: ApplicationContext) {
  const repository = new MusicRepository(db);
  const library = new MusicLibraryService(repository, broadcast, MUSIC_MAX_PLAYLIST_SIZE);

  const musicInput = z.object({
    query: z.string().trim().min(1).max(300),
    provider: z.enum(["all", "youtube", "youtube_music", "spotify"]).default("all"),
  });
  app.get(
    "/api/music/search",
    { config: { rateLimit: { max: 10, timeWindow: "1 minute" } } },
    async (req) => {
      const b = validate(musicInput, req.query);

      return musicSearch(b.query, b.provider, MUSIC_SEARCH_LIMIT);
    },
  );
  app.post("/api/music/resolve", async (req) => {
    if (!settings.musicEnabled)
      throw Object.assign(new Error("Music Player desativado"), { statusCode: 503 });

    const b = validate(z.object({ url: z.string().url().max(500) }), req.body);
    const url = classifyMusicInput(b.url);
    if (!url) throw Object.assign(new Error("URL inválida"), { statusCode: 400 });

    const provider = musicProviders.find(
      (p) => p.supportsUrl(url) && isMusicProviderEnabled(p.name),
    );
    if (!provider) throw Object.assign(new Error("Provedor indisponível"), { statusCode: 400 });

    return saveMusicTrack(await provider.resolve(url));
  });
  app.post("/api/music/import", async (req) => {
    if (!settings.musicEnabled)
      throw Object.assign(new Error("Music Player desativado"), { statusCode: 503 });

    const b = validate(z.object({ url: z.string().url().max(500) }), req.body);
    const url = classifyMusicInput(b.url);
    if (!url) throw Object.assign(new Error("URL inválida"), { statusCode: 400 });

    const provider = musicProviders.find(
      (p) => p.supportsUrl(url) && isMusicProviderEnabled(p.name),
    );
    if (!provider) throw Object.assign(new Error("Provedor indisponível"), { statusCode: 400 });

    const tracks = await provider.getPlaylist(url, MUSIC_MAX_PLAYLIST_SIZE);
    const result = db.transaction(() => {
      const name =
        `Importada: ${provider.name} ${url.searchParams.get("list") || url.pathname.split("/").pop() || ""}`.slice(
          0,
          100,
        );
      const row = repository.insertMusicPlaylists().run(name);
      const saved = tracks.map(saveMusicTrack);
      saved.forEach((track, position: number) =>
        repository.insertMusicPlaylistTracks().run(row.lastInsertRowid, track.id, position),
      );

      return {
        playlist: repository.selectMusicPlaylists().get(row.lastInsertRowid),
        tracks: saved,
      };
    })();
    broadcast("music.playlist.created", result.playlist);

    return result;
  });
  app.get("/api/music/playlists", async () => library.listPlaylists());
  app.post("/api/music/playlists", async (req) =>
    library.createPlaylist(
      validate(z.object({ name: z.string().trim().min(1).max(100) }), req.body).name,
    ),
  );
  app.get("/api/music/playlists/:id", async (req) =>
    library.getPlaylist(validate(id, req.params).id),
  );
  app.post("/api/music/playlists/:id/tracks", async (req) =>
    library.addPlaylistTrack(
      validate(id, req.params).id,
      validate(z.object({ trackId: z.number().int().positive() }), req.body).trackId,
    ),
  );
  app.delete("/api/music/playlists/:id", async (req) =>
    library.deletePlaylist(validate(id, req.params).id),
  );
  app.get("/api/music/favorites", async () => library.listFavorites());
  app.post("/api/music/favorites", async (req) =>
    library.addFavorite(
      validate(z.object({ trackId: z.number().int().positive() }), req.body).trackId,
    ),
  );
  app.delete("/api/music/favorites/:id", async (req) =>
    library.deleteFavorite(validate(id, req.params).id),
  );
  app.get("/api/music/history", async () => library.history());
  app.post("/api/music/queue", async (req) => {
    if (!settings.musicEnabled)
      throw Object.assign(new Error("Music Player desativado"), { statusCode: 503 });

    const b = validate(z.object({ url: z.string().url().max(500) }), req.body);
    const url = classifyMusicInput(b.url);
    if (!url) throw Object.assign(new Error("URL inválida"), { statusCode: 400 });

    const provider = musicProviders.find(
      (p) => p.supportsUrl(url) && isMusicProviderEnabled(p.name),
    );
    if (!provider) throw Object.assign(new Error("Provedor indisponível"), { statusCode: 400 });

    const track = await provider.resolve(url);
    if (!track.playable)
      throw Object.assign(
        new Error("Spotify fornece apenas metadados; selecione uma fonte de áudio autorizada"),
        { statusCode: 400 },
      );

    const saved = saveMusicTrack(track);
    if (playback.queue.length >= MUSIC_MAX_QUEUE_SIZE)
      throw Object.assign(new Error("Fila cheia"), { statusCode: 409 });

    return playback.enqueue({
      id: randomUUID(),
      soundId: 0,
      musicId: saved.id,
      requestedBy: "web",
      requestedName: "Painel",
      source: "web",
    });
  });
}
