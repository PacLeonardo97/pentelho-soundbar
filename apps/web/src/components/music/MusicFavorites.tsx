import type { MediaTarget } from "@soundbot/shared";
import { Heart, Play, Trash2 } from "lucide-react";

import { useMusicFavorites } from "../../features/music/hooks";
import { Button, Empty, Panel, SectionHeading } from "../ui";
import { MiniRow } from "./MiniRow";

export function MusicFavorites({ target = "teamspeak" }: { target?: MediaTarget }) {
  const model = useMusicFavorites(target);

  return (
    <Panel aria-labelledby="music-favorites-title">
      <SectionHeading
        id="music-favorites-title"
        title="Favoritos"
        description="Músicas salvas para encontrar depois."
      >
        <Heart size={19} className="shrink-0 text-slate-400" />
      </SectionHeading>
      {model.favorites.length === 0 ? (
        <Empty>As músicas favoritas aparecem aqui.</Empty>
      ) : (
        <div>
          {model.favorites.map((track) => (
            <MiniRow key={track.id} title={track.title} subtitle={track.artist}>
              {track.playable && (
                <Button
                  variant="subtle"
                  icon
                  title="Adicionar à fila"
                  aria-label={`Adicionar ${track.title} à fila`}
                  onClick={() => void model.addToQueue(track)}
                >
                  <Play size={16} />
                </Button>
              )}
              <Button
                variant="subtle"
                icon
                title="Remover dos favoritos"
                aria-label={`Remover ${track.title} dos favoritos`}
                onClick={() => track.id && void model.removeFavorite(track.id)}
              >
                <Trash2 size={16} />
              </Button>
            </MiniRow>
          ))}
        </div>
      )}
    </Panel>
  );
}
