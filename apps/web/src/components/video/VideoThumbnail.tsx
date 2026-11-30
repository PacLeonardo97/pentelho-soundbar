import { Film } from "lucide-react";

import { cx } from "../../lib/class-names";
import type { VideoItem } from "../../types/video";

export function VideoThumbnail({ video, className }: { video: VideoItem; className?: string }) {
  return video.thumbnailUrl ? (
    <img
      src={video.thumbnailUrl}
      alt=""
      loading="lazy"
      className={cx("aspect-video rounded-lg bg-[#253657] object-cover", className)}
    />
  ) : (
    <div
      className={cx(
        "grid aspect-video place-items-center rounded-lg bg-[#253657] text-indigo-300",
        className,
      )}
    >
      <Film size={24} />
    </div>
  );
}
