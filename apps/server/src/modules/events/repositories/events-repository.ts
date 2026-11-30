import type Database from "better-sqlite3";
export class EventsRepository {
  constructor(private readonly database: Database.Database) {}
  selectEventTriggers() {
    return this.database.prepare("SELECT * FROM event_triggers ORDER BY id DESC");
  }
  insertEventTriggers() {
    return this.database.prepare(
      "INSERT INTO event_triggers(event_type,target_uid,channel_id,sound_id,enabled) VALUES (?,?,?,?,?)",
    );
  }
  selectEventTriggers2() {
    return this.database.prepare("SELECT * FROM event_triggers WHERE id=?");
  }
  updateEventTriggers() {
    return this.database.prepare(
      "UPDATE event_triggers SET event_type=?,target_uid=?,channel_id=?,sound_id=?,enabled=?,updated_at=CURRENT_TIMESTAMP WHERE id=?",
    );
  }
  deleteEventTriggers() {
    return this.database.prepare("DELETE FROM event_triggers WHERE id=?");
  }
}
