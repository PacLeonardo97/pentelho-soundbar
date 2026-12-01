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

export const settingsService = new SettingsService(new SettingsRepository(db));
settingsService.initialize();
