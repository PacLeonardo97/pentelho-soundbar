import type Database from "better-sqlite3";
export class MusicRepository {
  constructor(private readonly database: Database.Database) {}
  insertMusicPlaylists() {
    return this.database.prepare("INSERT INTO music_playlists(name) VALUES (?)");
  }
  insertMusicPlaylistTracks() {
    return this.database.prepare(
      "INSERT INTO music_playlist_tracks(playlist_id,track_id,position) VALUES (?,?,?)",
    );
  }
  selectMusicPlaylists() {
    return this.database.prepare("SELECT * FROM music_playlists WHERE id=?");
  }
  selectMusicPlaylists2() {
    return this.database.prepare("SELECT * FROM music_playlists ORDER BY id DESC");
  }
  selectMusicPlaylistTracks() {
    return this.database.prepare(
      "SELECT t.* FROM music_playlist_tracks pt JOIN music_tracks t ON t.id=pt.track_id WHERE pt.playlist_id=? ORDER BY pt.position",
    );
  }
  selectMusicPlaylists3() {
    return this.database.prepare("SELECT 1 FROM music_playlists WHERE id=?");
  }
  selectMusicTracks() {
    return this.database.prepare("SELECT 1 FROM music_tracks WHERE id=?");
  }
  selectMusicPlaylistTracks2() {
    return this.database.prepare(
      "SELECT COUNT(*) n FROM music_playlist_tracks WHERE playlist_id=?",
    );
  }
  insertMusicPlaylistTracks2() {
    return this.database.prepare(
      "INSERT INTO music_playlist_tracks(playlist_id,track_id,position) VALUES (?,?,COALESCE((SELECT MAX(position)+1 FROM music_playlist_tracks WHERE playlist_id=?),0))",
    );
  }
  deleteMusicPlaylists() {
    return this.database.prepare("DELETE FROM music_playlists WHERE id=?");
  }
  selectMusicFavorites() {
    return this.database.prepare(
      "SELECT t.* FROM music_favorites f JOIN music_tracks t ON t.id=f.track_id ORDER BY f.created_at DESC",
    );
  }
  insertMusicFavorites() {
    return this.database.prepare("INSERT OR IGNORE INTO music_favorites(track_id) VALUES (?)");
  }
  deleteMusicFavorites() {
    return this.database.prepare("DELETE FROM music_favorites WHERE track_id=?");
  }
  selectMusicHistory() {
    return this.database.prepare(
      "SELECT h.*,t.title,t.artist,t.provider FROM music_history h LEFT JOIN music_tracks t ON t.id=h.track_id ORDER BY h.id DESC LIMIT 200",
    );
  }
}
