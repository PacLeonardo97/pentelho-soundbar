import type { MusicRepository } from "../repositories/music-repository.js";

export class MusicLibraryService {
  constructor(
    private readonly repository: MusicRepository,
    private readonly notify: (type: string, payload: unknown) => void,
    private readonly playlistLimit: number,
  ) {}

  listPlaylists() {
    return this.repository.selectMusicPlaylists2().all();
  }
  createPlaylist(name: string) {
    const result = this.repository.insertMusicPlaylists().run(name);
    this.notify("music.playlist.created", { id: result.lastInsertRowid });

    return this.repository.selectMusicPlaylists().get(result.lastInsertRowid);
  }
  getPlaylist(id: number) {
    return {
      playlist: this.repository.selectMusicPlaylists().get(id),
      tracks: this.repository.selectMusicPlaylistTracks().all(id),
    };
  }
  addPlaylistTrack(id: number, trackId: number) {
    if (
      !this.repository.selectMusicPlaylists3().get(id) ||
      !this.repository.selectMusicTracks().get(trackId)
    )
      throw Object.assign(new Error("Playlist ou música não encontrada"), { statusCode: 404 });

    const count = this.repository.selectMusicPlaylistTracks2().get(id) as { n: number };
    if (count.n >= this.playlistLimit)
      throw Object.assign(new Error("Playlist cheia"), { statusCode: 409 });
    this.repository.insertMusicPlaylistTracks2().run(id, trackId, id);
    this.notify("music.playlist.updated", { id });

    return { ok: true };
  }
  deletePlaylist(id: number) {
    this.repository.deleteMusicPlaylists().run(id);
    this.notify("music.playlist.deleted", { id });

    return { ok: true };
  }
  listFavorites() {
    return this.repository.selectMusicFavorites().all();
  }
  addFavorite(trackId: number) {
    if (!this.repository.selectMusicTracks().get(trackId))
      throw Object.assign(new Error("Música não encontrada"), { statusCode: 404 });
    this.repository.insertMusicFavorites().run(trackId);
    this.notify("music.favorites.updated", { trackId });

    return { ok: true };
  }
  deleteFavorite(trackId: number) {
    this.repository.deleteMusicFavorites().run(trackId);
    this.notify("music.favorites.updated", { trackId });

    return { ok: true };
  }
  history() {
    return this.repository.selectMusicHistory().all();
  }
}
