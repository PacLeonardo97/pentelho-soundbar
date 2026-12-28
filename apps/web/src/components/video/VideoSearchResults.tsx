import type { VideoMediaTarget } from "@soundbot/shared";

import { useVideoResults } from "../../features/video/hooks";
import { videoProvider, videoResolution, videoSize, videoTime } from "../../types/video";
import { Alert, CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoActions } from "./VideoActions";
import { VideoPagination } from "./VideoPagination";
import { VideoThumbnail } from "./VideoThumbnail";

function ResultsSkeleton() {
  return (
    <div className="grid gap-3">
      {[0, 1, 2].map((item) => (
        <div
          key={item}
          className="grid animate-pulse grid-cols-[112px_minmax(0,1fr)] gap-4 rounded-xl border border-[#2a3547] p-3"
        >
          <div className="aspect-video rounded-lg bg-slate-700/60" />
          <div className="grid content-center gap-2">
            <div className="h-4 w-2/3 rounded bg-slate-700/60" />
            <div className="h-3 w-1/2 rounded bg-slate-800" />
          </div>
        </div>
      ))}
    </div>
  );
}

export function VideoSearchResults({ target = "teamspeak" }: { target?: VideoMediaTarget }) {
  const model = useVideoResults(target);
  const data = model.results.data;

  return (
    <Panel aria-labelledby="video-results-title">
      <SectionHeading
        id="video-results-title"
        title="Resultados da pesquisa"
        description="Reproduza agora ou combine vídeos locais e do YouTube na mesma fila."
      >
        {data && <CountBadge value={data.meta.total} />}
      </SectionHeading>
      {model.results.isPending && !data && model.hasSearched ? (
        <ResultsSkeleton />
      ) : model.results.error ? (
        <Alert>{model.results.error.message}</Alert>
      ) : !model.hasSearched ? (
        <Empty>Digite um termo acima para pesquisar vídeos.</Empty>
      ) : !data?.data.length ? (
        <Empty>Nenhum vídeo encontrado para esta pesquisa.</Empty>
      ) : (
        <div className="grid gap-3">
          {data.data.map((video) => (
            <article
              key={`${video.provider}:${video.id}`}
              className="grid grid-cols-[112px_minmax(0,1fr)] gap-4 rounded-xl border border-[#2a3547] bg-[#111a29] p-3"
            >
              <VideoThumbnail video={video} className="w-28" />
              <div className="grid min-w-0 content-center gap-2">
                <div>
                  <strong className="line-clamp-2 text-slate-100">{video.title}</strong>
                  <p className="mt-1 text-xs text-slate-400">
                    {video.channel || videoProvider(video.provider)} · {videoTime(video.duration)}
                  </p>
                  {video.provider === "local" && (
                    <p className="mt-1 text-xs text-slate-500">
                      {videoResolution(video)} · {videoSize(video.sizeBytes)}
                    </p>
                  )}
                </div>
                <VideoActions model={model} video={video} compact />
              </div>
            </article>
          ))}
        </div>
      )}
      <VideoPagination meta={data?.meta} onPage={model.setSearchPage} />
    </Panel>
  );
}
