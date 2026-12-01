import { useStore } from "@tanstack/react-form";
import { FileVideo, Upload, X } from "lucide-react";
import { useRef, useState } from "react";
import { z } from "zod";

import { useVideoUpload } from "../../features/video/hooks";
import { useUploadProgress } from "../../features/video/upload";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { videoSize } from "../../types/video";
import { Button, Panel, SectionHeading, Tabs } from "../ui";
import { field, labelText } from "../ui-styles";
import { TorrentForm } from "./TorrentForm";

const acceptedVideoTypes = ".mp4,.mkv,.webm,.mov,.avi";

export function VideoUploadModal({ onClose }: { onClose: () => void }) {
  const model = useVideoUpload();
  const { data: torrentEnabled = false } = useApi<{ torrentEnabled?: boolean }, boolean>(
    "/settings",
    (settings) => settings.torrentEnabled === true,
  );
  const [tab, setTab] = useState<"file" | "torrent">("file");
  const activeTab = torrentEnabled ? tab : "file";
  const input = useRef<HTMLInputElement>(null);
  const form = useAppForm({
    defaultValues: { file: null as File | null, title: "", description: "" },
    validators: {
      onSubmit: z.object({
        file: z.custom<File>((value) => value instanceof File),
        title: z.string().trim().min(1),
        description: z.string(),
      }),
    },
    onSubmit: async ({ value }) => {
      if (value.file && (await model.upload(value.file, value.title, value.description))) onClose();
    },
  });
  const file = useStore(form.store, (state) => state.values.file);
  const [dragging, setDragging] = useState(false);

  function select(next: File | undefined) {
    if (!next) return;
    form.setFieldValue("file", next);
    form.setFieldValue("title", next.name.replace(/\.[^.]+$/, ""));
  }

  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center overflow-y-auto bg-black/75 p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="upload-video-title"
    >
      <Panel className="my-4 w-full max-w-2xl">
        <SectionHeading
          id="upload-video-title"
          title="Enviar vídeo"
          description="O arquivo será enviado integralmente ao servidor, sem conversão no navegador."
        >
          <Button
            variant="subtle"
            icon
            aria-label="Fechar"
            disabled={model.uploading}
            onClick={onClose}
          >
            <X size={18} />
          </Button>
        </SectionHeading>
        <Tabs
          value={activeTab}
          onChange={setTab}
          label="Origem do vídeo"
          disabled={model.uploading}
          items={[
            {
              value: "file",
              label: "Enviar arquivo",
              id: "video-upload-tab",
              panelId: "video-upload-panel",
            },
            ...(torrentEnabled
              ? [
                  {
                    value: "torrent" as const,
                    label: "Magnet Link",
                    id: "video-torrent-tab",
                    panelId: "video-torrent-panel",
                  },
                ]
              : []),
          ]}
        />
        <div
          id="video-upload-panel"
          role="tabpanel"
          aria-labelledby="video-upload-tab"
          hidden={activeTab !== "file"}
        >
          <button
            type="button"
            className={`grid w-full cursor-pointer place-items-center rounded-xl border-2 border-dashed px-6 py-10 text-center transition-colors ${
              dragging
                ? "border-blue-400 bg-blue-950/30"
                : "border-slate-600 bg-[#111a29] hover:border-slate-500"
            }`}
            onClick={() => input.current?.click()}
            onDragEnter={(event) => {
              event.preventDefault();
              setDragging(true);
            }}
            onDragOver={(event) => event.preventDefault()}
            onDragLeave={() => setDragging(false)}
            onDrop={(event) => {
              event.preventDefault();
              setDragging(false);
              select(event.dataTransfer.files[0]);
            }}
          >
            <span className="mb-3 grid size-12 place-items-center rounded-xl bg-blue-600 text-white">
              <Upload size={23} />
            </span>
            <strong className="text-slate-100">Arraste um vídeo ou clique para selecionar</strong>
            <span className="mt-2 text-sm text-slate-400">MP4, MKV, WebM, MOV ou AVI</span>
          </button>
          <input
            ref={input}
            className="sr-only"
            type="file"
            accept={acceptedVideoTypes}
            onChange={(event) => select(event.target.files?.[0])}
          />
          {file && (
            <div className="mt-4 flex items-center gap-3 rounded-xl border border-[#2a3547] bg-[#111a29] p-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-lg bg-[#253657] text-indigo-300">
                <FileVideo size={20} />
              </span>
              <div className="min-w-0">
                <strong className="block truncate text-sm text-slate-100">{file.name}</strong>
                <span className="text-xs text-slate-400">
                  {videoSize(file.size)} · {file.name.split(".").pop()?.toUpperCase()}
                </span>
              </div>
            </div>
          )}
          <div className="mt-5 grid gap-4">
            <label htmlFor="upload-title" className="grid gap-2">
              <span className={labelText}>Nome do vídeo</span>
              <form.AppField name="title">
                {(input) => (
                  <input.TextInput
                    id="upload-title"
                    className={field}
                    placeholder="Nome exibido na biblioteca"
                  />
                )}
              </form.AppField>
            </label>
            <label htmlFor="upload-description" className="grid gap-2">
              <span className={labelText}>Descrição opcional</span>
              <form.AppField name="description">
                {(input) => (
                  <input.TextArea
                    id="upload-description"
                    className={`${field} min-h-24 py-3`}
                    placeholder="Contexto ou observações sobre o vídeo"
                  />
                )}
              </form.AppField>
            </label>
          </div>
          {model.uploading && <UploadProgress />}
          <div className="mt-6 flex flex-wrap justify-end gap-2">
            {model.uploading ? (
              <Button variant="danger" onClick={model.cancelUpload}>
                Cancelar upload
              </Button>
            ) : (
              <>
                <Button variant="subtle" onClick={onClose}>
                  Cancelar
                </Button>
                <form.Subscribe
                  selector={(state) => Boolean(state.values.file && state.values.title.trim())}
                >
                  {(valid) => (
                    <Button disabled={!valid} onClick={() => void form.handleSubmit()}>
                      <Upload size={16} /> Enviar vídeo
                    </Button>
                  )}
                </form.Subscribe>
              </>
            )}
          </div>
        </div>
        {torrentEnabled && (
          <div
            id="video-torrent-panel"
            role="tabpanel"
            aria-labelledby="video-torrent-tab"
            hidden={activeTab !== "torrent"}
          >
            <TorrentForm onQueued={onClose} />
          </div>
        )}
      </Panel>
    </div>
  );
}

function UploadProgress() {
  const progress = useUploadProgress((state) => state.progress) ?? 0;

  return (
    <div className="mt-5">
      <div className="mb-2 flex justify-between text-sm text-slate-300">
        <span>Enviando arquivo</span>
        <strong>{progress}%</strong>
      </div>
      <div className="h-2 overflow-hidden rounded-full bg-slate-700">
        <div
          className="h-full rounded-full bg-blue-500 transition-[width]"
          style={{ width: `${progress}%` }}
        />
      </div>
    </div>
  );
}
