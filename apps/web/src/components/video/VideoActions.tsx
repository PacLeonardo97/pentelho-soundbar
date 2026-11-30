import { ListPlus, Play } from "lucide-react";

import type { useVideoActions } from "../../features/video/hooks";
type VideoModel = Pick<ReturnType<typeof useVideoActions>, "busy" | "play" | "enqueue">;
import type { VideoItem } from "../../types/video";
import { Button } from "../ui";

export function VideoActions({
  model,
  video,
  compact = false,
}: {
  model: VideoModel;
  video: VideoItem;
  compact?: boolean;
}) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button
        variant="secondary"
        icon={compact}
        disabled={model.busy}
        title="Reproduzir agora"
        aria-label={`Reproduzir ${video.title}`}
        onClick={() => void model.play(video)}
      >
        <Play size={16} /> {!compact && "Reproduzir"}
      </Button>
      <Button
        variant="subtle"
        icon={compact}
        disabled={model.busy}
        title="Adicionar à fila"
        aria-label={`Adicionar ${video.title} à fila`}
        onClick={() => void model.enqueue(video)}
      >
        <ListPlus size={17} /> {!compact && "Adicionar à fila"}
      </Button>
    </div>
  );
}
