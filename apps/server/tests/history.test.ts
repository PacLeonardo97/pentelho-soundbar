import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import Database from "better-sqlite3";

import { finishMusic, listHistory, markMusicPlaying, recordMusicQueued } from "../src/history.js";
import { VideoCollectionsRepository } from "../src/modules/video/repositories/video-collections-repository.js";
import {
  TorrentSourceRepository,
  torrentVideo,
} from "../src/modules/video/torrent/source-repository.js";
import { PaginationHandler } from "../src/shared/pagination-handler.js";

function migration(database: Database.Database, version: number) {
  database.exec(
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Test fixture path comes from mkdtemp or a fixed migration URL, never a request.
    readFileSync(
      new URL(
        `../migrations/${String(version).padStart(3, "0")}_${version === 1 ? "initial" : version === 2 ? "music" : "music_history_requests"}.sql`,
        import.meta.url,
      ),
      "utf8",
    ),
  );
}

void test("comandos de música aparecem no histórico junto dos sons locais", () => {
  const database = new Database(":memory:");
  migration(database, 1);
  migration(database, 2);
  database
    .prepare(
      "INSERT INTO music_tracks(provider,provider_id,title,artist,url) VALUES ('youtube','abcdefghijk','Love Is Gone','David Guetta','https://www.youtube.com/watch?v=abcdefghijk')",
    )
    .run();
  database
    .prepare(
      "INSERT INTO music_history(track_id,requested_by,status) VALUES (1,'usuario-antigo','completed')",
    )
    .run();
  migration(database, 3);

  for (const name of ["004_video_library.sql", "005_video_collections.sql", "006_history.sql"]) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Names come exclusively from this fixed migration fixture list.
    database.exec(readFileSync(new URL(`../migrations/${name}`, import.meta.url), "utf8"));
  }

  const request = {
    id: "fila-1",
    musicId: 1,
    requestedBy: "uid-123",
    requestedName: "Maria",
    commandName: "play",
    source: "teamspeak" as const,
  };
  recordMusicQueued(database, request);
  recordMusicQueued(database, request);

  let entries = listHistory(database) as Array<Record<string, unknown>>;
  assert.equal(entries.filter((entry) => entry.requested_by === "uid-123").length, 1);
  assert.equal(entries.find((entry) => entry.requested_by === "uid-123")?.status, "queued");
  assert.equal(entries.find((entry) => entry.requested_by === "uid-123")?.requested_name, "Maria");
  assert.equal(entries.find((entry) => entry.requested_by === "uid-123")?.command_name, "play");
  assert.equal(entries.find((entry) => entry.requested_by === "uid-123")?.title, "Love Is Gone");

  markMusicPlaying(database, request.id);
  finishMusic(database, request.id, "completed");
  database
    .prepare(
      "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms) VALUES ('Risada','r.mp3','r.mp3','r.mp3','audio/mpeg',1,1000)",
    )
    .run();
  database
    .prepare(
      "INSERT INTO playback_history(sound_id,requested_by,source,status) VALUES (1,'uid-456','teamspeak','completed')",
    )
    .run();
  entries = listHistory(database) as Array<Record<string, unknown>>;
  assert.equal(entries.find((entry) => entry.requested_by === "uid-123")?.status, "completed");
  assert.equal(entries.find((entry) => entry.requested_by === "uid-456")?.title, "Risada");
  assert.equal(
    entries.find((entry) => entry.requested_by === "usuario-antigo")?.title,
    "Love Is Gone",
  );
  assert.equal(
    entries.find((entry) => entry.requested_by === "uid-123")?.source_url,
    "https://www.youtube.com/watch?v=abcdefghijk",
  );
  database.close();
});

void test("histórico de vídeo e geral expõem links do YouTube e magnet de torrents novos e legados", () => {
  const database = new Database(":memory:");

  for (const file of [
    "001_initial.sql",
    "002_music.sql",
    "003_music_history_requests.sql",
    "004_video_library.sql",
    "005_video_collections.sql",
    "006_history.sql",
    "007_torrent_sources.sql",
    "008_unified_queue.sql",
  ]) {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migrations in an isolated in-memory test DB.
    database.exec(readFileSync(new URL(`../migrations/${file}`, import.meta.url), "utf8"));
  }

  const magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Filme";
  const torrentRepo = new TorrentSourceRepository(database);
  const saved = torrentRepo.save({
    info_hash: "0123456789abcdef0123456789abcdef01234567",
    file_index: 0,
    magnet,
    file_path: "filme.mkv",
    file_size: 1024,
    title: "Filme Torrent",
    description: "",
  });

  const video = torrentVideo(saved);
  assert.equal(video.sourceUrl, undefined);

  const collections = new VideoCollectionsRepository(database);
  collections.start(video, { requestedBy: "admin", source: "web" });

  collections.start(
    {
      id: "dQw4w9WgXcQ",
      provider: "youtube",
      sourceUrl: "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
      title: "Vídeo YouTube",
      description: "",
      thumbnailUrl: "",
      duration: 212,
      width: 1280,
      height: 720,
      fps: 30,
      sizeBytes: 0,
      createdAt: "",
    },
    { requestedBy: "admin", source: "web" },
  );

  const videoHistory = collections.history(new PaginationHandler({})).data;
  assert.equal(
    videoHistory.find((entry) => entry.video.provider === "torrent")?.video.sourceUrl,
    magnet,
  );
  assert.equal(
    videoHistory.find((entry) => entry.video.provider === "youtube")?.video.sourceUrl,
    "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  );

  const globalHistory = listHistory(database);
  const torrentEntry = globalHistory.find((entry) => entry.title === "Filme Torrent");
  const youtubeEntry = globalHistory.find((entry) => entry.title === "Vídeo YouTube");
  assert.equal((torrentEntry?.metadata.video as { sourceUrl?: string })?.sourceUrl, magnet);
  assert.equal(
    (youtubeEntry?.metadata.video as { sourceUrl?: string })?.sourceUrl,
    "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
  );
  database.close();
});
