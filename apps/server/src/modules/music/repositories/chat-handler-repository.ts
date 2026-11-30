import type { Command } from "@soundbot/shared";
import type Database from "better-sqlite3";
export class ChatHandlerRepository {
  constructor(private readonly database: Database.Database) {}
  selectCommands() {
    return this.database.prepare(
      "SELECT trigger,name FROM commands WHERE enabled=1 ORDER BY trigger",
    );
  }
  selectSounds() {
    return this.database.prepare("SELECT name FROM sounds ORDER BY name LIMIT 30");
  }
  selectSounds2() {
    return this.database.prepare("SELECT id,name FROM sounds WHERE lower(name)=lower(?)");
  }
  selectCommands2() {
    return this.database.prepare<[string], Command & { permission: string }>(
      "SELECT * FROM commands WHERE trigger=?",
    );
  }
  selectSounds3() {
    return this.database.prepare("SELECT name FROM sounds WHERE id=?");
  }
}
