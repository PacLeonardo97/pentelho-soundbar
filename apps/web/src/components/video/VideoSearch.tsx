import type { VideoMediaTarget } from "@soundbot/shared";
import { Link, Search } from "lucide-react";
import type { SubmitEvent } from "react";

import { useVideoSearch } from "../../features/video/hooks";
import { mediaTargetLabel } from "../../lib/media-target";
import { Button, Panel, SectionHeading } from "../ui";

export function VideoSearch({ target }: { target: VideoMediaTarget }) {
  const model = useVideoSearch(target);
  function submit(event: SubmitEvent) {
    event.preventDefault();
    void model.form.handleSubmit();
  }

  return (
    <Panel aria-labelledby="video-search-title">
      <SectionHeading
        id="video-search-title"
        title="Pesquisar vídeos"
        description={`Encontre vídeos locais ou pesquise por nome e URL no YouTube para enviar à fila de ${mediaTargetLabel(target)}.`}
      />
      <form
        className="grid items-end gap-4 md:grid-cols-[minmax(0,1fr)_minmax(160px,200px)_auto]"
        onSubmit={submit}
      >
        <model.form.AppField name="query">
          {(fieldApi) => (
            <fieldApi.TextInput
              id="video-query"
              label="Nome do vídeo ou URL"
              placeholder={
                model.provider === "local"
                  ? "Ex.: gravação da reunião"
                  : "Ex.: trailer ou https://youtu.be/…"
              }
            />
          )}
        </model.form.AppField>
        <div className="min-w-0">
          <model.form.AppField name="provider">
            {(fieldApi) => (
              <fieldApi.SelectInput label="Origem" id="video-provider">
                <option value="local">Local</option>
                <option value="youtube">YouTube</option>
              </fieldApi.SelectInput>
            )}
          </model.form.AppField>
        </div>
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
      <p className="mt-3 text-xs text-slate-400">
        A busca é iniciada automaticamente após uma breve pausa na digitação.
      </p>
    </Panel>
  );
}
