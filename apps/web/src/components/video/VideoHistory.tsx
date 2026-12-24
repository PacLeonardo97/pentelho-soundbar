import type { VideoMediaTarget } from "@soundbot/shared";

import { useVideoHistory } from "../../features/video/hooks";
import { mediaTargetLabel } from "../../lib/media-target";
import { videoProvider, videoTime } from "../../types/video";
import { HistorySourceLink } from "../HistorySourceLink";
import { CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoActions } from "./VideoActions";
import { VideoPagination } from "./VideoPagination";
import { VideoThumbnail } from "./VideoThumbnail";

export function VideoHistory({ target = "teamspeak" }: { target?: VideoMediaTarget }) {
  const model = useVideoHistory(target);
  const data = model.history.data;

  return (
    <Panel aria-labelledby="video-history-title">
      <SectionHeading
        id="video-history-title"
        title="Histórico"
        description="Transmissões recentes disponíveis para repetir."
      >
        {data && <CountBadge value={data.meta.total} />}
      </SectionHeading>
      {!data?.data.length ? (
        <Empty>Nenhum vídeo foi reproduzido ainda.</Empty>
      ) : (
        <div className="divide-y divide-[#2d3b50]">
          {data.data.map((item) => (
            <article
              key={item.id}
              className="grid grid-cols-[88px_minmax(0,1fr)] items-center gap-3 py-3 first:pt-0 last:pb-0 sm:grid-cols-[88px_minmax(0,1fr)_auto]"
            >
              <VideoThumbnail video={item.video} className="w-[88px]" />
              <div className="min-w-0">
                <strong className="block truncate text-sm text-slate-100">
                  {item.video.title}
                </strong>
                <p className="mt-1 text-xs text-slate-400">
                  {mediaTargetLabel(item.targetAdapter)} · {videoProvider(item.video.provider)} ·{" "}
                  {item.video.provider === "torrent" && !item.video.duration
                    ? "Duração indisponível"
                    : videoTime(item.video.duration)}{" "}
                  · {new Date(item.playedAt).toLocaleString("pt-BR")}
                </p>
                <HistorySourceLink url={item.video.sourceUrl} />
              </div>
              <div className="col-start-2 sm:col-start-auto">
                <VideoActions model={model} video={item.video} compact />
              </div>
            </article>
          ))}
        </div>
      )}
      <VideoPagination meta={data?.meta} onPage={model.setHistoryPage} />
    </Panel>
  );
}
