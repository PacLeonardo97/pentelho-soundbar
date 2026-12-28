import type { VideoMediaTarget } from "@soundbot/shared";
import { Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { z } from "zod";

import { useVideoLibrary } from "../../features/video/hooks";
import { useAppForm } from "../../forms/form";
import type { VideoItem } from "../../types/video";
import { videoResolution, videoSize, videoTime } from "../../types/video";
import { Modal } from "../Modal";
import { Button, ConfirmDialog, CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoActions } from "./VideoActions";
import { VideoPagination } from "./VideoPagination";
import { VideoThumbnail } from "./VideoThumbnail";

function ProcessingState({ video }: { video: VideoItem }) {
  if (!video.processingStatus && !video.thumbnailStatus) return null;

  return (
    <p className="mt-2 text-xs text-amber-300">
      {video.processingStatus && video.processingStatus !== "ready"
        ? `Metadados: ${video.processingStatus}`
        : ""}
      {video.thumbnailStatus && video.thumbnailStatus !== "ready"
        ? `${video.processingStatus !== "ready" ? " · " : ""}Miniatura: ${video.thumbnailStatus}`
        : ""}
    </p>
  );
}

export function VideoLibrary({ target = "teamspeak" }: { target?: VideoMediaTarget }) {
  const model = useVideoLibrary(target);
  const [editing, setEditing] = useState<VideoItem | null>(null);
  const [videoToDelete, setVideoToDelete] = useState<VideoItem | null>(null);

  const [deletePending, setDeletePending] = useState(false);

  const [deleteError, setDeleteError] = useState<string | null>(null);
  const form = useAppForm({
    defaultValues: { title: "", description: "" },
    validators: {
      onSubmit: z.object({ title: z.string().trim().min(1), description: z.string() }),
    },
    onSubmit: async ({ value }) => {
      if (editing && (await model.edit(editing, value.title, value.description))) setEditing(null);
    },
  });
  const data = model.library.data;

  function startEdit(video: VideoItem) {
    setEditing(video);
    form.reset({ title: video.title, description: video.description ?? "" });
  }

  async function handleDeleteVideo() {
    if (!videoToDelete) return;

    setDeletePending(true);
    setDeleteError(null);

    try {
      const success = await model.remove(videoToDelete);

      if (success) {
        setVideoToDelete(null);
      } else {
        setDeleteError("Não foi possível excluir o vídeo.");
      }
    } finally {
      setDeletePending(false);
    }
  }

  return (
    <>
      <Panel aria-labelledby="video-library-title">
        <SectionHeading
          id="video-library-title"
          title="Biblioteca local"
          description="Vídeos disponíveis no servidor para transmissão."
        >
          {data && <CountBadge value={data.meta.total} />}
        </SectionHeading>
        {model.library.isPending ? (
          <div className="grid gap-4 sm:grid-cols-2">
            {[0, 1, 2, 3].map((item) => (
              <div
                key={item}
                className="aspect-[4/3] motion-safe:animate-pulse rounded-xl bg-slate-800"
              />
            ))}
          </div>
        ) : !data?.data.length ? (
          <Empty>Nenhum vídeo foi enviado para a biblioteca.</Empty>
        ) : (
          <div className="grid gap-4 sm:grid-cols-2">
            {data.data.map((video) => (
              <article
                key={video.id}
                className="overflow-hidden rounded-xl border border-[#2a3547] bg-[#111a29]"
              >
                <VideoThumbnail video={video} className="w-full rounded-none" />
                <div className="grid gap-3 p-4">
                  <div className="min-w-0">
                    <strong className="line-clamp-2 text-slate-100">{video.title}</strong>
                    <p className="mt-1 text-xs text-slate-400">
                      {videoTime(video.duration)} · {videoResolution(video)} ·{" "}
                      {video.fps ? `${video.fps} FPS` : "FPS indisponível"}
                    </p>
                    <p className="mt-1 text-xs text-slate-400">
                      {videoSize(video.sizeBytes)} ·{" "}
                      {video.createdAt
                        ? new Date(video.createdAt).toLocaleDateString("pt-BR")
                        : "Data indisponível"}
                    </p>
                    <ProcessingState video={video} />
                  </div>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <VideoActions model={model} video={video} compact />
                    <div className="flex gap-2">
                      <Button
                        variant="subtle"
                        icon
                        aria-label={`Editar ${video.title}`}
                        onClick={() => startEdit(video)}
                      >
                        <Pencil size={16} />
                      </Button>
                      <Button
                        variant="danger"
                        icon
                        disabled={model.busy}
                        aria-label={`Excluir ${video.title}`}
                        onClick={() => {
                          setDeleteError(null);
                          setVideoToDelete(video);
                        }}
                      >
                        <Trash2 size={16} />
                      </Button>
                    </div>
                  </div>
                </div>
              </article>
            ))}
          </div>
        )}
        <VideoPagination meta={data?.meta} onPage={model.setPage} />
      </Panel>
      {editing && (
        <Modal
          title="Editar vídeo"
          onClose={() => setEditing(null)}
          closeDisabled={model.busy}
          className="max-w-lg"
        >
          <div className="grid gap-4">
            <form.AppField name="title">
              {(input) => <input.TextInput id="edit-title" label="Nome" />}
            </form.AppField>
            <form.AppField name="description">
              {(input) => (
                <input.TextArea id="edit-description" label="Descrição" inputClassName="min-h-28" />
              )}
            </form.AppField>
            <div className="flex justify-end gap-2">
              <Button variant="subtle" onClick={() => setEditing(null)}>
                Cancelar
              </Button>
              <form.Subscribe selector={(state) => state.values.title}>
                {(title) => (
                  <Button
                    disabled={!title.trim() || model.busy}
                    onClick={() => void form.handleSubmit()}
                  >
                    Salvar alterações
                  </Button>
                )}
              </form.Subscribe>
            </div>
          </div>
        </Modal>
      )}

      <ConfirmDialog
        open={videoToDelete !== null}
        title="Excluir vídeo?"
        description={
          <>
            O vídeo <strong className="text-slate-100">{videoToDelete?.title}</strong> será removido
            permanentemente da biblioteca.
          </>
        }
        variant="danger"
        confirmLabel="Excluir vídeo"
        pending={deletePending}
        error={deleteError}
        onCancel={() => {
          setVideoToDelete(null);
          setDeleteError(null);
        }}
        onConfirm={() => void handleDeleteVideo()}
      />
    </>
  );
}
