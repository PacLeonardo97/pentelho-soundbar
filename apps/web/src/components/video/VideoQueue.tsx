import type { VideoMediaTarget } from "@soundbot/shared";

import { MediaQueue } from "../queue/MediaQueue";

export function VideoQueue({ target = "teamspeak" }: { target?: VideoMediaTarget }) {
  return <MediaQueue id="video-queue-title" target={target} />;
}
