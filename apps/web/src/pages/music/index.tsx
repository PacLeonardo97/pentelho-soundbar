import { MediaHistory } from "../../components/history/MediaHistory";
import { MusicNotice } from "../../components/FeatureNotices";
import { MusicFavorites } from "../../components/music/MusicFavorites";
import { MusicPlayer } from "../../components/music/MusicPlayer";
import { MusicPlaylists } from "../../components/music/MusicPlaylists";
import { MusicResults } from "../../components/music/MusicResults";
import { MusicSearch } from "../../components/music/MusicSearch";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { PageHeader } from "../../components/ui";

export function Music() {
  return (
    <div className="grid gap-4 pb-7 sm:gap-6">
      <PageHeader
        title="Music Player"
        description="Encontre músicas e controle o som do seu canal."
      />
      <MusicNotice />
      <MusicSearch />
      <div className="grid items-start gap-4 sm:gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(360px,0.9fr)]">
        <div className="grid min-w-0 gap-4 sm:gap-6">
          <MusicResults />
          <MusicFavorites />
          <MediaHistory kind="music" />
        </div>
        <div className="grid min-w-0 gap-4 sm:gap-6">
          <MusicPlayer />
          <MediaQueue id="music-queue-title" />
          <MusicPlaylists />
        </div>
      </div>
    </div>
  );
}
