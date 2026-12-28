import type { MediaTarget, UnifiedQueueItem } from "@soundbot/shared";
import { ArrowDown, ArrowUp, AudioLines, GripVertical, ListMusic, Trash2 } from "lucide-react";
import { useRef, useState } from "react";

import { useMediaQueue } from "../../features/queue/hooks";
import { formatDuration } from "../../types/music";
import { videoProvider, videoSize, videoTime } from "../../types/video";
import { Alert, Button, ConfirmDialog, CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoThumbnail } from "../video/VideoThumbnail";
import { PrefetchBadge } from "./PrefetchBadge";

const kindLabel: Record<UnifiedQueueItem["kind"], string> = {
  video: "Vídeo",
  music: "Música",
  sound: "Som",
};

const kindBadgeTone: Record<UnifiedQueueItem["kind"], string> = {
  video: "bg-indigo-500/20 text-indigo-300",
  music: "bg-sky-500/20 text-sky-300",
  sound: "bg-emerald-500/20 text-emerald-300",
};

const musicProviderLabel: Record<string, string> = {
  youtube: "YouTube",
  youtube_music: "YouTube Music",
  spotify: "Spotify",
};

function itemSubtitle(item: UnifiedQueueItem) {
  if (item.kind === "video" && item.video) {
    const duration =
      item.video.provider === "torrent" && !item.video.duration
        ? "Duração indisponível"
        : videoTime(item.video.duration);
    const size =
      item.video.provider === "torrent" && item.video.sizeBytes
        ? ` · ${videoSize(item.video.sizeBytes)}`
        : "";

    return `${videoProvider(item.video.provider)} · ${duration}${size}`;
  }

  if (item.kind === "music") {
    const provider = musicProviderLabel[item.provider ?? ""] ?? "Música";

    return `${provider} · ${formatDuration(item.durationMs)}`;
  }

  return `Som · ${item.durationMs ? `${(item.durationMs / 1000).toFixed(1)}s` : "Áudio local"}`;
}

function ItemVisual({ item }: { item: UnifiedQueueItem }) {
  if (item.kind === "video" && item.video)
    return <VideoThumbnail video={item.video} className="w-full" />;

  return (
    <div className="grid aspect-video w-full shrink-0 place-items-center rounded-lg bg-[#1d2b45] text-indigo-300">
      {item.kind === "music" ? <ListMusic size={20} /> : <AudioLines size={20} />}
    </div>
  );
}

export function MediaQueue({
  id = "media-queue-title",
  target,
}: {
  id?: string;
  target?: MediaTarget;
}) {
  const model = useMediaQueue(target);
  const dragged = useRef<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [clearPending, setClearPending] = useState(false);
  const [clearError, setClearError] = useState<string | null>(null);

  async function handleClearQueue() {
    setClearPending(true);
    setClearError(null);

    try {
      const success = await model.clearQueue();

      if (success) {
        setConfirmClear(false);
      } else {
        setClearError("Não foi possível limpar a fila de reprodução.");
      }
    } finally {
      setClearPending(false);
    }
  }

  const [moveError, setMoveError] = useState(false);

  async function move(source: number, target: number) {
    if (model.busy || source < 0 || target < 0 || target >= model.queue.length || source === target)
      return;
    setMoveError(false);

    const reordered = [...model.queue];
    const [item] = reordered.splice(source, 1);
    if (!item) return;
    reordered.splice(target, 0, item);
    setMoveError(!(await model.moveQueue(reordered)));
  }

  return (
    <Panel aria-labelledby={id}>
      <SectionHeading
        id={id}
        title="Fila de reprodução"
        description="Aqui aparecem os sons, as músicas e os vídeos que vão tocar. Arraste um item ou use as setas para mudar sua posição."
      >
        <CountBadge value={model.queue.length} />
      </SectionHeading>
      {model.queue.length === 0 ? (
        <Empty>Adicione um som, música ou vídeo para começar a fila.</Empty>
      ) : (
        <>
          {moveError && (
            <Alert tone="error">
              Não foi possível mudar a ordem da fila. Tente mover o item novamente.
            </Alert>
          )}
          <div className="grid max-h-[520px] gap-2 overflow-auto pr-1">
            {model.queue.map((item, index) => (
              <article
                key={item.id}
                draggable
                onDragStart={() => (dragged.current = item.id)}
                onDragEnd={() => (dragged.current = null)}
                onDragOver={(event) => event.preventDefault()}
                onDrop={() => {
                  const source = model.queue.findIndex((entry) => entry.id === dragged.current);
                  dragged.current = null;
                  void move(source, index);
                }}
                className="grid cursor-grab grid-cols-[auto_52px_minmax(0,1fr)] items-center gap-2 sm:grid-cols-[auto_72px_minmax(0,1fr)_auto] rounded-xl border border-[#2a3547] bg-[#111a29] p-2 active:cursor-grabbing"
              >
                <GripVertical size={17} className="text-slate-500" />
                <ItemVisual item={item} />
                <div className="min-w-0">
                  <div className="mb-1 flex flex-wrap items-center gap-1.5">
                    <span className="text-[10px] font-bold uppercase tracking-wider text-indigo-300 tabular-nums">
                      {index === 0 ? "Próximo" : `Posição ${index + 1}`}
                    </span>
                    <span
                      className={`rounded-md px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${kindBadgeTone[item.kind]}`}
                    >
                      {kindLabel[item.kind]}
                    </span>
                  </div>
                  <strong className="block truncate text-sm text-slate-100">{item.title}</strong>
                  <small className="block truncate text-xs text-slate-400 tabular-nums">
                    {itemSubtitle(item)}
                  </small>
                  {index === 0 && <PrefetchBadge itemId={item.id} />}
                </div>
                <div className="col-span-full flex justify-end gap-1 sm:col-auto">
                  <Button
                    type="button"
                    variant="subtle"
                    icon
                    title="Mover para cima"
                    aria-label={`Mover ${item.title} para cima`}
                    aria-disabled={model.busy || index === 0}
                    className="aria-disabled:opacity-40"
                    onClick={() => void move(index, index - 1)}
                  >
                    <ArrowUp size={16} />
                  </Button>
                  <Button
                    type="button"
                    variant="subtle"
                    icon
                    title="Mover para baixo"
                    aria-label={`Mover ${item.title} para baixo`}
                    aria-disabled={model.busy || index + 1 === model.queue.length}
                    className="aria-disabled:opacity-40"
                    onClick={() => void move(index, index + 1)}
                  >
                    <ArrowDown size={16} />
                  </Button>
                  <Button
                    variant="danger"
                    icon
                    aria-label={`Remover ${item.title} da fila`}
                    disabled={model.busy}
                    onClick={() => void model.removeQueue(item.id)}
                  >
                    <Trash2 size={16} />
                  </Button>
                </div>
              </article>
            ))}
          </div>
          <div className="mt-4 flex justify-end border-t border-[#2d3b50] pt-4">
            <Button
              variant="danger"
              disabled={model.busy}
              onClick={() => {
                setClearError(null);
                setConfirmClear(true);
              }}
            >
              Limpar fila
            </Button>
          </div>
        </>
      )}
      <ConfirmDialog
        open={confirmClear}
        title="Limpar fila de reprodução?"
        description="Todos os itens pendentes serão removidos da fila de reprodução."
        variant="danger"
        confirmLabel="Limpar fila"
        pending={clearPending}
        error={clearError}
        onCancel={() => {
          setConfirmClear(false);
          setClearError(null);
        }}
        onConfirm={() => void handleClearQueue()}
      />
    </Panel>
  );
}
