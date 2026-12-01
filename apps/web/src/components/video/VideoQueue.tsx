import { GripVertical, Trash2 } from "lucide-react";
import { useRef } from "react";

import { useVideoQueue } from "../../features/video/hooks";
import { videoProvider, videoSize, videoTime } from "../../types/video";
import { Button, CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoThumbnail } from "./VideoThumbnail";

export function VideoQueue() {
  const model = useVideoQueue();
  const dragged = useRef<string | null>(null);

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
    <Panel aria-labelledby="video-queue-title">
      <SectionHeading
        id="video-queue-title"
        title="Fila de reprodução"
        description="Arraste os itens para definir a próxima transmissão."
      >
        <CountBadge value={model.queue.length} />
      </SectionHeading>
      {model.queue.length === 0 ? (
        <Empty>A fila de vídeos está vazia.</Empty>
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
                <VideoThumbnail video={item.video} className="w-[72px]" />
                <div className="min-w-0">
                  <span className="mb-1 block text-[10px] font-bold uppercase tracking-wider text-indigo-300">
                    {index === 0 ? "Próximo" : `Posição ${index + 1}`}
                  </span>
                  <strong className="block truncate text-sm text-slate-100">
                    {item.video.title}
                  </strong>
                  <small className="text-xs text-slate-400">
                    {videoProvider(item.video.provider)} ·{" "}
                    {item.video.provider === "torrent" && !item.video.duration
                      ? "Duração indisponível"
                      : videoTime(item.video.duration)}
                    {item.video.provider === "torrent" && item.video.sizeBytes
                      ? ` · ${videoSize(item.video.sizeBytes)}`
                      : ""}
                  </small>
                </div>
                <Button
                  variant="danger"
                  icon
                  aria-label={`Remover ${item.video.title} da fila`}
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
                if (window.confirm("Limpar toda a fila de vídeos?")) void model.clearQueue();
              }}
            >
              Limpar fila
            </Button>
          </div>
        </>
      )}
    </Panel>
  );
}
