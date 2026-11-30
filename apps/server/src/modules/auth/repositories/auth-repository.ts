import type Database from "better-sqlite3";
export class AuthRepository {
  constructor(private readonly database: Database.Database) {}
  selectUsers() {
    return this.database.prepare("SELECT * FROM users WHERE username=?");
  }
}
