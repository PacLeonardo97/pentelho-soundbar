import type { UnifiedQueueItem } from "@soundbot/shared";
import { AudioLines, GripVertical, ListMusic, Trash2 } from "lucide-react";
import { useRef, useState } from "react";

import { useMediaQueue } from "../../features/queue/hooks";
import { formatDuration } from "../../types/music";
import { videoProvider, videoSize, videoTime } from "../../types/video";
import { Button, ConfirmDialog, CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoThumbnail } from "../video/VideoThumbnail";
import { PrefetchBadge } from "./PrefetchBadge";

const kindLabel: Record<UnifiedQueueItem["kind"], string> = {
  video: "Vídeo",
  music: "Música",
  sound: "Soundboard",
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

  return `Soundboard · ${item.durationMs ? `${(item.durationMs / 1000).toFixed(1)}s` : "Áudio local"}`;
}

function ItemVisual({ item }: { item: UnifiedQueueItem }) {
  if (item.kind === "video" && item.video)
    return <VideoThumbnail video={item.video} className="w-[72px]" />;

  return (
    <div className="grid aspect-video w-[72px] shrink-0 place-items-center rounded-lg bg-[#1d2b45] text-indigo-300">
      {item.kind === "music" ? <ListMusic size={20} /> : <AudioLines size={20} />}
    </div>
  );
}

export function MediaQueue({ id = "media-queue-title" }: { id?: string }) {
  const model = useMediaQueue();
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

  async function drop(target: number) {
    const source = model.queue.findIndex((item) => item.id === dragged.current);
    if (source < 0 || source === target) return;

    const reordered = [...model.queue];
    const [item] = reordered.splice(source, 1);
    if (!item) return;
    reordered.splice(target, 0, item);
    dragged.current = null;
    await model.moveQueue(reordered);
  }

  return (
    <Panel aria-labelledby={id}>
      <SectionHeading
        id={id}
        title="Fila de reprodução"
        description="Fila unificada de vídeos, músicas e soundboard. Arraste para reordenar."
      >
        <CountBadge value={model.queue.length} />
      </SectionHeading>
      {model.queue.length === 0 ? (
        <Empty>A fila de reprodução está vazia.</Empty>
      ) : (
        <>
          <div className="grid max-h-[520px] gap-2 overflow-auto pr-1">
            {model.queue.map((item, index) => (
              <article
                key={item.id}
                draggable
                onDragStart={() => (dragged.current = item.id)}
                onDragEnd={() => (dragged.current = null)}
                onDragOver={(event) => event.preventDefault()}
                onDrop={() => void drop(index)}
                className="grid cursor-grab grid-cols-[auto_72px_minmax(0,1fr)_auto] items-center gap-3 rounded-xl border border-[#2a3547] bg-[#111a29] p-2 active:cursor-grabbing"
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
                <Button
                  variant="danger"
                  icon
                  aria-label={`Remover ${item.title} da fila`}
                  disabled={model.busy}
                  onClick={() => void model.removeQueue(item.id)}
                >
                  <Trash2 size={16} />
                </Button>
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
