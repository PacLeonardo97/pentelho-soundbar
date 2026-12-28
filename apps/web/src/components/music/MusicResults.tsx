import type { MediaTarget } from "@soundbot/shared";
import { Heart, ListPlus, Play } from "lucide-react";

import { useMusicResults } from "../../features/music/hooks";
import { formatDuration } from "../../types/music";
import { Button, CountBadge, Empty, Panel, SectionHeading } from "../ui";

export function MusicResults({ target = "teamspeak" }: { target?: MediaTarget }) {
  const model = useMusicResults(target);

  return (
    <Panel aria-labelledby="music-results-title">
      <SectionHeading
        id="music-results-title"
        title="Resultados"
        description="Escolha uma faixa para adicionar à fila ou salvar."
      >
        {model.results.length > 0 && <CountBadge value={model.results.length} />}
      </SectionHeading>
      {model.results.length === 0 ? (
        <Empty>
          {model.hasSearched
            ? "Nenhuma música encontrada."
            : "Pesquise acima para ver as músicas aqui."}
        </Empty>
      ) : (
        <ul className="divide-y divide-[#2d3b50]">
          {model.results.map((track) => (
            <li
              className="grid grid-cols-[48px_minmax(0,1fr)] items-center gap-3 py-3.5 first:pt-0 last:pb-0 sm:grid-cols-[54px_minmax(0,1fr)_auto_auto] sm:gap-4"
              key={`${track.provider}:${track.providerId}`}
            >
              {track.thumbnail ? (
                <img
                  className="size-12 rounded-lg bg-[#253657] object-cover sm:size-[54px]"
                  src={track.thumbnail}
                  alt=""
                  loading="lazy"
                />
              ) : (
                <div className="grid size-12 place-items-center rounded-lg bg-[#253657] text-2xl text-indigo-300 sm:size-[54px]">
                  ♪
                </div>
              )}
              <div className="grid min-w-0 gap-1">
                <strong className="truncate text-slate-100" title={track.title}>
                  {track.title}
                </strong>
                <span className="text-[13px] text-slate-400">
                  {track.artist} · {formatDuration(track.durationMs)}
                </span>
              </div>
              <span className="col-start-2 justify-self-start whitespace-nowrap rounded-full border border-slate-600 bg-[#1c2940] px-2.5 py-1 text-[11px] text-slate-300 sm:col-start-auto">
                {track.provider === "youtube_music"
                  ? "YouTube Music"
                  : track.provider === "youtube"
                    ? "YouTube"
                    : "Spotify"}
              </span>
              <div className="col-span-2 flex items-center justify-end gap-2 sm:col-span-1">
                <Button
                  variant="subtle"
                  icon
                  title="Salvar nos favoritos"
                  aria-label={`Favoritar ${track.title}`}
                  onClick={() => void model.saveFavorite(track)}
                >
                  <Heart size={17} />
                </Button>
                <Button
                  variant="subtle"
                  icon
                  title="Salvar na playlist"
                  aria-label={`Salvar ${track.title} na playlist`}
                  disabled={!model.selectedPlaylistId}
                  onClick={() => void model.saveToPlaylist(track)}
                >
                  <ListPlus size={18} />
                </Button>
                {track.playable && (
                  <Button onClick={() => void model.addToQueue(track)}>
                    <Play size={15} /> Adicionar
                  </Button>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
