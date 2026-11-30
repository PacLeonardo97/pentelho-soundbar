import type Database from "better-sqlite3";
export class SoundboardRepository {
  constructor(private readonly database: Database.Database) {}
  selectSounds() {
    return this.database.prepare("SELECT * FROM sounds ORDER BY name");
  }
  selectSounds2() {
    return this.database.prepare("SELECT * FROM sounds WHERE id=?");
  }
  insertSounds() {
    return this.database.prepare(
      "INSERT INTO sounds(name,original_filename,stored_filename,file_path,mime_type,size_bytes,duration_ms,volume) VALUES (?,?,?,?,?,?,?,?)",
    );
  }
  updateSounds() {
    return this.database.prepare(
      "UPDATE sounds SET name=COALESCE(?,name),volume=COALESCE(?,volume),updated_at=CURRENT_TIMESTAMP WHERE id=?",
    );
  }
  selectCommands() {
    return this.database.prepare("SELECT COUNT(*) n FROM commands WHERE sound_id=?");
  }
  selectEventTriggers() {
    return this.database.prepare("SELECT COUNT(*) n FROM event_triggers WHERE sound_id=?");
  }
  deleteSounds() {
    return this.database.prepare("DELETE FROM sounds WHERE id=?");
  }
  selectSounds3() {
    return this.database.prepare("SELECT file_path,mime_type FROM sounds WHERE id=?");
  }
  selectCommands2() {
    return this.database.prepare("SELECT * FROM commands ORDER BY name");
  }
  selectCommands3() {
    return this.database.prepare("SELECT * FROM commands WHERE id=?");
  }
  insertCommands() {
    return this.database.prepare(
      "INSERT INTO commands(name,description,trigger,sound_id,enabled,cooldown_seconds,permission) VALUES (?,?,?,?,?,?,?)",
    );
  }
  updateCommands() {
    return this.database.prepare(
      "UPDATE commands SET name=?,description=?,trigger=?,sound_id=?,enabled=?,cooldown_seconds=?,permission=?,updated_at=CURRENT_TIMESTAMP WHERE id=?",
    );
  }
  deleteCommands() {
    return this.database.prepare("DELETE FROM commands WHERE id=?");
  }
}
