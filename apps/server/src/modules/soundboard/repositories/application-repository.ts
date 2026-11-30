import type Database from "better-sqlite3";
export class ApplicationRepository {
  constructor(private readonly database: Database.Database) {}
  insertMusicTracks() {
    return this.database.prepare(
      "INSERT INTO music_tracks(provider,provider_id,title,artist,album,duration_ms,thumbnail,url,playable) VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(provider,provider_id) DO UPDATE SET title=excluded.title,artist=excluded.artist,album=excluded.album,duration_ms=excluded.duration_ms,thumbnail=excluded.thumbnail,url=excluded.url,playable=excluded.playable",
    );
  }
  selectMusicTracks() {
    return this.database.prepare("SELECT * FROM music_tracks WHERE provider=? AND provider_id=?");
  }
}
