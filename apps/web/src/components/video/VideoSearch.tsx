import { Link, Search } from "lucide-react";
import type { FormEvent } from "react";

import { useVideoSearch } from "../../features/video/hooks";
import { Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

export function VideoSearch() {
  const model = useVideoSearch();
  function submit(event: FormEvent) {
    event.preventDefault();
    void model.form.handleSubmit();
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
        <label htmlFor="video-query" className="grid min-w-0 gap-2">
          <span className={labelText}>Nome do vídeo ou URL</span>
          <model.form.AppField name="query">
            {(fieldApi) => (
              <fieldApi.TextInput
                id="video-query"
                className={field}
                placeholder={
                  model.provider === "local"
                    ? "Ex.: gravação da reunião"
                    : "Ex.: trailer ou https://youtu.be/…"
                }
              />
            )}
          </model.form.AppField>
        </label>
        <label htmlFor="video-provider" className="grid min-w-0 gap-2">
          <span className={labelText}>Provedor</span>
          <model.form.AppField name="provider">
            {(fieldApi) => (
              <fieldApi.SelectInput id="video-provider" className={field}>
                <option value="local">Local</option>
                <option value="youtube">YouTube</option>
              </fieldApi.SelectInput>
            )}
          </model.form.AppField>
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
