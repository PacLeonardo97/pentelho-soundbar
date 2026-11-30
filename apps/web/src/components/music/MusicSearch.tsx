import { Search } from "lucide-react";
import type { FormEvent } from "react";

import { useMusicSearchForm } from "../../features/music/hooks";
import { Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

export function MusicSearch() {
  const model = useMusicSearchForm();
  function submit(event: FormEvent) {
    event.preventDefault();
    void model.form.handleSubmit();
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
        <label htmlFor="music-query" className="grid min-w-0 gap-2">
          <span className={labelText}>Nome da música ou URL</span>
          <model.form.AppField name="query">
            {(fieldApi) => (
              <fieldApi.TextInput
                id="music-query"
                className={field}
                placeholder="Ex.: Love Is Gone"
                required
              />
            )}
          </model.form.AppField>
        </label>
        <label htmlFor="music-provider" className="grid min-w-0 gap-2">
          <span className={labelText}>Provedor</span>
          <model.form.AppField name="provider">
            {(fieldApi) => (
              <fieldApi.SelectInput id="music-provider" className={field}>
                <option value="all">Todos</option>
                <option value="youtube">YouTube</option>
                <option value="youtube_music">YouTube Music</option>
                <option value="spotify">Spotify</option>
              </fieldApi.SelectInput>
            )}
          </model.form.AppField>
        </label>
        <div className="flex flex-wrap gap-2.5 md:col-span-2 xl:col-span-1">
          <Button type="submit" className="flex-1 xl:flex-none" disabled={model.searching}>
            <Search size={17} /> {model.searching ? "Pesquisando…" : "Pesquisar"}
          </Button>
          <model.form.Subscribe selector={(state) => state.values.query}>
            {(query) => (
              <Button
                variant="secondary"
                className="flex-1 xl:flex-none"
                type="button"
                disabled={model.searching || !query.trim()}
                onClick={() => void model.importPlaylist()}
              >
                Importar playlist
              </Button>
            )}
          </model.form.Subscribe>
        </div>
      </form>
    </Panel>
  );
}
