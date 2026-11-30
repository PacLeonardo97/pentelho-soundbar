import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import Database from "better-sqlite3";

import { finishMusic, listHistory, markMusicPlaying, recordMusicQueued } from "../src/history.js";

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
  database.close();
});
