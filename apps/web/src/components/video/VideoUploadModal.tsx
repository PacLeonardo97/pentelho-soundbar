import type { VideoMediaTarget } from "@soundbot/shared";
import { useSelector } from "@tanstack/react-form";
import { FileVideo, Upload } from "lucide-react";
import { useState } from "react";
import { z } from "zod";

import { useVideoUpload } from "../../features/video/hooks";
import { useUploadProgress } from "../../features/video/upload";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { mediaTargetLabel } from "../../lib/media-target";
import { videoSize } from "../../types/video";
import { Modal } from "../Modal";
import { Button, FileInput, Tabs } from "../ui";
import { TorrentForm } from "./TorrentForm";

const acceptedVideoTypes = ".mp4,.mkv,.webm,.mov,.avi";

export function VideoUploadModal({
  defaultTarget,
  onClose,
  onQueued,
}: {
  defaultTarget: VideoMediaTarget;
  onClose: () => void;
  onQueued?: (target: VideoMediaTarget) => void;
}) {
  const model = useVideoUpload(defaultTarget);
  const { data: torrentEnabled = false } = useApi<{ torrentEnabled?: boolean }, boolean>(
    "/settings",
    (settings) => settings.torrentEnabled === true,
  );
  const [tab, setTab] = useState<"file" | "torrent">("file");
  const activeTab = torrentEnabled ? tab : "file";

  const form = useAppForm({
    defaultValues: {
      file: null as File | null,
      title: "",
      description: "",
      target: defaultTarget,
    },
    validators: {
      onSubmit: z.object({
        file: z.custom<File>((value) => value instanceof File),
        title: z.string().trim().min(1),
        description: z.string(),
        target: z.enum(["web", "teamspeak", "discord"]),
      }),
    },
    onSubmit: async ({ value }) => {
      if (
        value.file &&
        (await model.upload(value.file, value.title, value.description, value.target))
      ) {
        onQueued?.(value.target);
        onClose();
      }
    },
  });
  const file = useSelector(form.store, (state) => state.values.file);
  const selectedTarget = useSelector(form.store, (state) => state.values.target);

  function select(next: File | undefined) {
    if (!next) return;
    form.setFieldValue("file", next);
    form.setFieldValue("title", next.name.replace(/\.[^.]+$/, ""));
  }

  return (
    <Modal
      title="Enviar vídeo"
      description={
        activeTab === "torrent"
          ? "Adicione um vídeo por Magnet Link para transmissão sob demanda na fila escolhida."
          : "Envie o vídeo ao servidor e adicione-o automaticamente à fila da plataforma escolhida."
      }
      onClose={onClose}
      closeDisabled={model.uploading}
      className="max-w-2xl"
    >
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
        <div className="mb-4 min-w-0">
          <form.AppField name="target">
            {(input) => (
              <input.SelectInput
                id="upload-target"
                label="Destino da reprodução"
                required
                disabled={model.uploading}
              >
                <option value="web">Web</option>
                <option value="teamspeak">TeamSpeak</option>
                <option value="discord">Discord</option>
              </input.SelectInput>
            )}
          </form.AppField>
          <p className="mt-1.5 text-xs text-indigo-300">
            O vídeo será enviado para a fila de <strong>{mediaTargetLabel(selectedTarget)}</strong>.
          </p>
        </div>
        <FileInput
          variant="dropzone"
          accept={acceptedVideoTypes}
          label="Arraste um vídeo ou clique para selecionar"
          description="MP4, MKV, WebM, MOV ou AVI"
          onFilesChange={(files) => select(files[0])}
          disabled={model.uploading}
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
          <form.AppField name="title">
            {(input) => (
              <input.TextInput
                id="upload-title"
                label="Nome do vídeo"
                placeholder="Nome exibido na biblioteca"
              />
            )}
          </form.AppField>
          <form.AppField name="description">
            {(input) => (
              <input.TextArea
                id="upload-description"
                label="Descrição opcional"
                placeholder="Contexto ou observações sobre o vídeo"
              />
            )}
          </form.AppField>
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
                    <Upload size={16} /> Enviar para {mediaTargetLabel(selectedTarget)}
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
          <TorrentForm
            defaultTarget={defaultTarget}
            onQueued={(chosenTarget) => {
              onQueued?.(chosenTarget);
              onClose();
            }}
          />
        </div>
      )}
    </Modal>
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
