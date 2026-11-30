import type { Command } from "@soundbot/shared";
import type Database from "better-sqlite3";
export class AudioRepository {
  constructor(private readonly database: Database.Database) {}
  selectCommands() {
    return this.database.prepare<[number], Command & { permission: string }>(
      "SELECT * FROM commands WHERE id=?",
    );
  }
  selectMusicTracks() {
    return this.database.prepare("SELECT title FROM music_tracks WHERE id=?");
  }
  selectSounds() {
    return this.database.prepare("SELECT name FROM sounds WHERE id=?");
  }
  selectSounds2() {
    return this.database.prepare("SELECT id FROM sounds WHERE id=?");
  }
}
