import { Search } from "lucide-react";
import type { FormEvent } from "react";

import type { MusicPlayerModel } from "../../hooks/useMusicPlayer";
import { Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

export function MusicSearch({ model }: { model: MusicPlayerModel }) {
  function submit(event: FormEvent) {
    event.preventDefault();
    void model.search();
  }

  return (
    <Panel aria-labelledby="music-search-title">
      <SectionHeading
        id="music-search-title"
        title="Encontre uma música"
        description="Busque pelo nome ou cole um link para escolher o que tocar."
      />
      <form
        className="grid items-end gap-4 md:grid-cols-[minmax(0,1fr)_minmax(160px,200px)] xl:grid-cols-[minmax(0,1fr)_minmax(170px,200px)_auto]"
        onSubmit={submit}
      >
        <label className="grid min-w-0 gap-2">
          <span className={labelText}>Nome da música ou URL</span>
          <input
            className={field}
            value={model.searchText}
            onChange={(e) => model.setSearchText(e.target.value)}
            placeholder="Ex.: Love Is Gone"
            required
          />
        </label>
        <label className="grid min-w-0 gap-2">
          <span className={labelText}>Provedor</span>
          <select
            className={field}
            value={model.provider}
            onChange={(e) => model.setProvider(e.target.value)}
          >
            <option value="all">Todos</option>
            <option value="youtube">YouTube</option>
            <option value="youtube_music">YouTube Music</option>
            <option value="spotify">Spotify</option>
          </select>
        </label>
        <div className="flex flex-wrap gap-2.5 md:col-span-2 xl:col-span-1">
          <Button type="submit" className="flex-1 xl:flex-none" disabled={model.searching}>
            <Search size={17} /> {model.searching ? "Pesquisando…" : "Pesquisar"}
          </Button>
          <Button
            variant="secondary"
            className="flex-1 xl:flex-none"
            type="button"
            disabled={model.searching || !model.searchText.trim()}
            onClick={() => void model.importPlaylist()}
          >
            Importar playlist
          </Button>
        </div>
      </form>
    </Panel>
  );
}
