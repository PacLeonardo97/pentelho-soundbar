import { Link, Search } from "lucide-react";
import type { FormEvent } from "react";

import type { VideoModel } from "../../hooks/useVideoPlayer";
import { Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

export function VideoSearch({ model }: { model: VideoModel }) {
  function submit(event: FormEvent) {
    event.preventDefault();
    model.find();
  }

  return (
    <Panel aria-labelledby="video-search-title">
      <SectionHeading
        id="video-search-title"
        title="Pesquisar vídeos"
        description="Encontre vídeos locais ou pesquise por nome e URL no YouTube."
      />
      <form
        className="grid items-end gap-4 md:grid-cols-[minmax(0,1fr)_minmax(160px,200px)_auto]"
        onSubmit={submit}
      >
        <label className="grid min-w-0 gap-2">
          <span className={labelText}>Nome do vídeo ou URL</span>
          <input
            className={field}
            value={model.query}
            onChange={(event) => model.setQuery(event.target.value)}
            placeholder={
              model.provider === "local"
                ? "Ex.: gravação da reunião"
                : "Ex.: trailer ou https://youtu.be/…"
            }
          />
        </label>
        <label className="grid min-w-0 gap-2">
          <span className={labelText}>Provedor</span>
          <select
            className={field}
            value={model.provider}
            onChange={(event) => model.setProvider(event.target.value as "local" | "youtube")}
          >
            <option value="local">Local</option>
            <option value="youtube">YouTube</option>
          </select>
        </label>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" disabled={!model.query.trim() || model.results.isFetching}>
            <Search size={17} /> {model.results.isFetching ? "Pesquisando…" : "Pesquisar"}
          </Button>
          {model.provider === "youtube" && (
            <Button
              type="button"
              variant="secondary"
              disabled={!model.query.trim() || model.busy}
              onClick={() => void model.submitUrl()}
            >
              <Link size={16} /> Adicionar URL
            </Button>
          )}
        </div>
      </form>
      <p className="mt-3 text-xs text-slate-500">
        A busca é iniciada automaticamente após uma breve pausa na digitação.
      </p>
    </Panel>
  );
}
