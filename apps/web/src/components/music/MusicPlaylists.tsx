import type { SubmitEvent } from "react";

import { useMusicPlaylists } from "../../features/music/hooks";
import { SelectField } from "../SelectField";
import { Button, Panel, SectionHeading } from "../ui";
import { muted } from "../ui-styles";
import { MiniRow } from "./MiniRow";

export function MusicPlaylists() {
  const model = useMusicPlaylists();
  function create(event: SubmitEvent) {
    event.preventDefault();
    void model.form.handleSubmit();
  }

  return (
    <Panel aria-labelledby="music-playlists-title">
      <SectionHeading
        id="music-playlists-title"
        title="Playlists"
        description="Crie uma lista e salve faixas dos resultados."
      />
      <form className="mb-5 flex items-center gap-2.5" onSubmit={create}>
        <model.form.AppField name="name">
          {(fieldApi) => (
            <fieldApi.TextInput
              id="music-playlist-name"
              className="flex-1"
              label="Nome da playlist"
              required
            />
          )}
        </model.form.AppField>
        <Button type="submit">Criar</Button>
      </form>
      <div className="min-w-0">
        <SelectField
          label="Playlist selecionada"

          value={model.selectedPlaylistId}
          onChange={(e) => model.setSelectedPlaylistId(e.target.value)}
        >
          <option value="">Escolha uma playlist</option>
          {model.playlists.map((playlist) => (
            <option value={playlist.id} key={playlist.id}>
              {playlist.name}
            </option>
          ))}
        </SelectField>
      </div>
      {model.selectedPlaylistId && (
        <div className="mt-4 max-h-72 overflow-auto">
          {model.selectedPlaylist?.tracks.length ? (
            model.selectedPlaylist.tracks.map((track, index) => (
              <MiniRow
                key={track.id}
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
