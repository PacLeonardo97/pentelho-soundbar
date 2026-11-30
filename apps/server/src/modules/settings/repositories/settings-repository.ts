import type Database from "better-sqlite3";

export class SettingsRepository {
  constructor(private readonly database: Database.Database) {}
  get(key: string) {
    return (
      this.database.prepare("SELECT value FROM settings WHERE key=?").get(key) as
        { value: string } | undefined
    )?.value;
  }
  insert(key: string, value: unknown) {
    this.database
      .prepare("INSERT INTO settings(key,value) VALUES (?,?) ON CONFLICT(key) DO NOTHING")
      .run(key, JSON.stringify(value));
  }
  set(key: string, value: unknown) {
    this.database
      .prepare(
        "INSERT INTO settings(key,value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=CURRENT_TIMESTAMP",
      )
      .run(key, JSON.stringify(value));
  }
  transaction<T>(action: () => T): T {
    return this.database.transaction(action)();
  }
}
