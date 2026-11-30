import type { FormEvent } from "react";

import type { MusicPlayerModel } from "../../hooks/useMusicPlayer";
import { cx } from "../../lib/class-names";
import { Button, Panel, SectionHeading } from "../ui";
import { field, labelText, muted } from "../ui-styles";
import { MiniRow } from "./MiniRow";

export function MusicPlaylists({ model }: { model: MusicPlayerModel }) {
  function create(event: FormEvent) {
    event.preventDefault();
    void model.createPlaylist();
  }

  return (
    <Panel aria-labelledby="music-playlists-title">
      <SectionHeading
        id="music-playlists-title"
        title="Playlists"
        description="Crie uma lista e salve faixas dos resultados."
      />
      <form className="mb-5 flex gap-2.5" onSubmit={create}>
        <input
          className={cx(field, "flex-1")}
          aria-label="Nome da playlist"
          value={model.playlistName}
          onChange={(e) => model.setPlaylistName(e.target.value)}
          placeholder="Nome da playlist"
          required
        />
        <Button type="submit">Criar</Button>
      </form>
      <label className="grid min-w-0 gap-2">
        <span className={labelText}>Playlist selecionada</span>
        <select
          className={field}
          value={model.selectedPlaylistId}
          onChange={(e) => model.setSelectedPlaylistId(e.target.value)}
        >
          <option value="">Escolha uma playlist</option>
          {model.playlists.map((playlist) => (
            <option value={playlist.id} key={playlist.id}>
              {playlist.name}
            </option>
          ))}
        </select>
      </label>
      {model.selectedPlaylistId && (
        <div className="mt-4 max-h-72 overflow-auto">
          {model.selectedPlaylist?.tracks.length ? (
            model.selectedPlaylist.tracks.map((track, index) => (
              <MiniRow
                key={`${track.id}:${index}`}
                title={`${index + 1}. ${track.title}`}
                subtitle={track.artist}
              />
            ))
          ) : (
            <p className={muted}>Esta playlist ainda está vazia.</p>
          )}
        </div>
      )}
    </Panel>
  );
}
