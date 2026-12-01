import { mkdirSync, readFileSync } from "node:fs";
import { dirname } from "node:path";

import Database from "better-sqlite3";

import { env } from "../../config/environment.js";
import { SettingsRepository } from "../../modules/settings/repositories/settings-repository.js";
import { SettingsService } from "../../modules/settings/services/settings-service.js";
// eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
mkdirSync(dirname(env.db), { recursive: true });
// eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
mkdirSync(env.sounds, { recursive: true });
// eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
mkdirSync(env.identity, { recursive: true });

export const db = new Database(env.db);
db.pragma("journal_mode = WAL");
db.pragma("foreign_keys = ON");
db.pragma("busy_timeout = 5000");
// eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
db.exec(readFileSync(new URL("../../../migrations/001_initial.sql", import.meta.url), "utf8"));
db.prepare("INSERT OR IGNORE INTO migrations(version) VALUES (1)").run();
if (!db.prepare("SELECT 1 FROM migrations WHERE version=2").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
    db.exec(readFileSync(new URL("../../../migrations/002_music.sql", import.meta.url), "utf8"));
    db.prepare("INSERT INTO migrations(version) VALUES (2)").run();
  })();
if (!db.prepare("SELECT 1 FROM migrations WHERE version=3").get())
  db.transaction(() => {
    db.exec(
      // eslint-disable-next-line security/detect-non-literal-fs-filename -- Trusted runtime storage directory configured by the operator; no request input.
      readFileSync(
        new URL("../../../migrations/003_music_history_requests.sql", import.meta.url),
        "utf8",
      ),
    );
    db.prepare("INSERT INTO migrations(version) VALUES (3)").run();
  })();
db.prepare(
  "UPDATE music_history SET status='interrupted',error_message='Reprodução interrompida pela reinicialização' WHERE status='playing'",
).run();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=4").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration URL, no request input.
    const migration = readFileSync(
      new URL("../../../migrations/004_video_library.sql", import.meta.url),
      "utf8",
    );
    db.exec(migration);
    db.prepare("INSERT INTO migrations(version) VALUES (4)").run();
  })();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=5").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration URL, no request input.
    const migration = readFileSync(
      new URL("../../../migrations/005_video_collections.sql", import.meta.url),
      "utf8",
    );
    db.exec(migration);
    db.prepare("INSERT INTO migrations(version) VALUES (5)").run();
  })();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=6").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed migration URL under the repository, never derived from request input.
    db.exec(readFileSync(new URL("../../../migrations/006_history.sql", import.meta.url), "utf8"));
    db.prepare("INSERT INTO migrations(version) VALUES (6)").run();
  })();

db.prepare(
  "UPDATE playback_history SET status='interrupted',error_message='Reprodução interrompida pela reinicialização' WHERE status='playing'",
).run();
db.prepare(
  "UPDATE video_history SET status='stopped',error='Reprodução interrompida pela reinicialização' WHERE status='playing'",
).run();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=7").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration, never derived from user input.
    const migration = readFileSync(
      new URL("../../../migrations/007_torrent_sources.sql", import.meta.url),
      "utf8",
    );
    db.exec(migration);
    db.prepare("INSERT INTO migrations(version) VALUES (7)").run();
  })();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=8").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration, never derived from user input.
    const migration = readFileSync(
      new URL("../../../migrations/008_unified_queue.sql", import.meta.url),
      "utf8",
    );
    db.exec(migration);

    const legacy = db.prepare("SELECT value FROM settings WHERE key='music_queue'").get() as
      { value: string } | undefined;
    if (legacy) {
      try {
        const parsed: unknown = JSON.parse(legacy.value);
        if (Array.isArray(parsed)) {
          let position = (
            db.prepare("SELECT COALESCE(MAX(position),-1)+1 value FROM media_queue").get() as {
              value: number;
            }
          ).value;
          const insert = db.prepare(
            "INSERT OR IGNORE INTO media_queue(id,kind,position,payload_json,request_json) VALUES (?,?,?,?,?)",
          );

          for (const item of parsed) {
            if (
              !item ||
              typeof item !== "object" ||
              typeof item.id !== "string" ||
              typeof item.soundId !== "number" ||
              typeof item.requestedBy !== "string" ||
              typeof item.source !== "string"
            )
              continue;

            const isMusic = typeof item.musicId === "number" && item.musicId > 0;
            const payload = isMusic
              ? {
                  musicId: item.musicId,
                  ...(typeof item.seekMs === "number" ? { seekMs: item.seekMs } : {}),
                }
              : {
                  soundId: item.soundId,
                  ...(typeof item.seekMs === "number" ? { seekMs: item.seekMs } : {}),
                };
            const request = {
              requestedBy: item.requestedBy,
              ...(typeof item.requestedName === "string"
                ? { requestedName: item.requestedName }
                : {}),
              source: item.source,
              ...(typeof item.commandName === "string" ? { commandName: item.commandName } : {}),
              ...(typeof item.commandId === "number" ? { commandId: item.commandId } : {}),
            };
            insert.run(
              item.id,
              isMusic ? "music" : "sound",
              position++,
              JSON.stringify(payload),
              JSON.stringify(request),
            );
          }
        }
      } catch {
        /* Invalid legacy music_queue JSON is ignored during migration. */
      }

      db.prepare("DELETE FROM settings WHERE key='music_queue'").run();
    }

    db.prepare("INSERT INTO migrations(version) VALUES (8)").run();
  })();

if (!db.prepare("SELECT 1 FROM migrations WHERE version=9").get())
  db.transaction(() => {
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- Fixed repository migration, never derived from user input.
    const migration = readFileSync(
      new URL("../../../migrations/009_dht_nodes.sql", import.meta.url),
      "utf8",
    );
    db.exec(migration);
    db.prepare("INSERT INTO migrations(version) VALUES (9)").run();
  })();

export const settingsService = new SettingsService(new SettingsRepository(db));
settingsService.initialize();
