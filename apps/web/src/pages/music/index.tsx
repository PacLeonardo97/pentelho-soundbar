import { MusicFavorites } from "../../components/music/MusicFavorites";
import { MusicPlayer } from "../../components/music/MusicPlayer";
import { MusicPlaylists } from "../../components/music/MusicPlaylists";
import { MusicResults } from "../../components/music/MusicResults";
import { MusicSearch } from "../../components/music/MusicSearch";
import { Alert, PageHeader } from "../../components/ui";
import { useMusicPlayer } from "../../hooks/useMusicPlayer";

export function Music() {
  const model = useMusicPlayer();

  return (
    <div className="grid gap-4 pb-7 sm:gap-6">
      <PageHeader
        title="Music Player"
        description="Encontre músicas e controle o som do seu canal."
      />
      {model.error && <Alert>{model.error}</Alert>}
      <MusicSearch model={model} />
      <div className="grid items-start gap-4 sm:gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(360px,0.9fr)]">
        <div className="grid min-w-0 gap-4 sm:gap-6">
          <MusicResults model={model} />
          <MusicFavorites model={model} />
        </div>
        <div className="grid min-w-0 gap-4 sm:gap-6">
          <MusicPlayer model={model} />
          <MusicPlaylists model={model} />
        </div>
      </div>
    </div>
  );
}
