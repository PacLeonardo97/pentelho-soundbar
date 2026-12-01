import { useTorrentForm } from "../../features/video/torrent";
import { videoSize } from "../../types/video";
import { Alert, Button } from "../ui";
import { field, labelText } from "../ui-styles";

export function TorrentForm({ onQueued }: { onQueued: () => void }) {
  const model = useTorrentForm(onQueued);
  const form = model.form;

  return (
    <form
      className="grid gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <label htmlFor="torrent-magnet" className="grid gap-2">
        <span className={labelText}>Magnet Link</span>
        <form.AppField name="magnet">
          {(input) => (
            <input.TextArea
              id="torrent-magnet"
              className={`${field} min-h-24 py-3`}
              required
              maxLength={8192}
              placeholder="magnet:?xt=urn:btih:…"
            />
          )}
        </form.AppField>
      </label>
      <Button
        type="button"
        variant="secondary"
        disabled={model.resolving || model.pending}
        onClick={model.resolve}
      >
        {model.resolving ? "Buscando informações…" : "Buscar informações"}
      </Button>
      {model.error && <Alert>{model.error}</Alert>}
      {model.metadata && (
        <div className="grid gap-2 rounded-xl border border-[#2a3547] bg-[#111a29] p-4 text-sm text-slate-300">
          <strong>{model.metadata.name}</strong>
          <span>
            Total: {videoSize(model.metadata.totalBytes)} · Peers na resolução:{" "}
            {model.metadata.peers}
          </span>
          {!model.valid && (
            <p className="text-amber-300">
              Magnet alterado. Busque as informações novamente antes de adicionar.
            </p>
          )}
          <label htmlFor="torrent-file" className="grid gap-2">
            <span className={labelText}>Arquivo de vídeo</span>
            <form.AppField name="fileIndex">
              {(input) => (
                <input.SelectInput
                  id="torrent-file"
                  className={field}
                  required
                  disabled={!model.valid || model.pending}
                >
                  <option value="">Selecione o arquivo</option>
                  {model.selectedFile &&
                    !model.files?.data.some((file) => file.index === model.selectedFile!.index) && (
                      <option value={model.selectedFile.index}>
                        {model.selectedFile.path} · {videoSize(model.selectedFile.sizeBytes)}
                      </option>
                    )}
                  {model.files?.data.map((file) => (
                    <option key={file.index} value={file.index}>
                      {file.path} · {videoSize(file.sizeBytes)}
                    </option>
                  ))}
                </input.SelectInput>
              )}
            </form.AppField>
          </label>
          {(model.files?.meta.totalPages ?? 0) > 1 && (
            <div className="flex items-center justify-between gap-2">
              <Button
                type="button"
                variant="subtle"
                disabled={!model.files?.meta.hasPreviousPage}
                onClick={() => model.setPage(model.page - 1)}
              >
                Anterior
              </Button>
              <span>
                Página {model.page} de {model.files?.meta.totalPages}
              </span>
              <Button
                type="button"
                variant="subtle"
                disabled={!model.files?.meta.hasNextPage}
                onClick={() => model.setPage(model.page + 1)}
              >
                Próxima
              </Button>
            </div>
          )}
        </div>
      )}
      <label htmlFor="torrent-title" className="grid gap-2">
        <span className={labelText}>Título personalizado (opcional)</span>
        <form.AppField name="title">
          {(input) => <input.TextInput id="torrent-title" className={field} maxLength={200} />}
        </form.AppField>
      </label>
      <label htmlFor="torrent-description" className="grid gap-2">
        <span className={labelText}>Descrição (opcional)</span>
        <form.AppField name="description">
          {(input) => (
            <input.TextArea
              id="torrent-description"
              className={`${field} min-h-24 py-3`}
              maxLength={5000}
            />
          )}
        </form.AppField>
      </label>
      <p className="text-sm text-slate-400">
        O vídeo será transmitido sob demanda e não será armazenado permanentemente na biblioteca.
      </p>
      <form.Subscribe selector={(state) => state.values.fileIndex}>
        {(selected) => (
          <Button
            type="submit"
            disabled={!model.valid || !selected || model.pending || model.resolving}
          >
            {model.pending ? "Adicionando…" : "Adicionar à fila"}
          </Button>
        )}
      </form.Subscribe>
    </form>
  );
}
