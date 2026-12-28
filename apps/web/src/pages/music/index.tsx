import type { MediaTarget } from "@soundbot/shared";
import { useState } from "react";

import { MusicNotice } from "../../components/FeatureNotices";
import { MediaHistory } from "../../components/history/MediaHistory";
import { MusicFavorites } from "../../components/music/MusicFavorites";
import { MusicPlayer } from "../../components/music/MusicPlayer";
import { MusicPlaylists } from "../../components/music/MusicPlaylists";
import { MusicResults } from "../../components/music/MusicResults";
import { MusicSearch } from "../../components/music/MusicSearch";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { PageHeader, Tabs } from "../../components/ui";
import { audioTargetTabs, mediaTargetLabel } from "../../lib/media-target";

export function Music() {
  const [target, setTarget] = useState<MediaTarget>("teamspeak");

  return (
    <div className="grid gap-4 pb-7 sm:gap-6">
      <PageHeader
        title="Música"
        description="Encontre músicas e controle a reprodução no destino escolhido."
      />
      <Tabs
        value={target}
        items={audioTargetTabs("music")}
        onChange={setTarget}
        label="Destino de reprodução de músicas"
      />
      <div
        id={`music-panel-${target}`}
        role="tabpanel"
        aria-labelledby={`music-tab-${target}`}
        className="grid gap-4 sm:gap-6"
      >
        <MusicNotice />
        <MusicSearch />
        <div className="grid items-start gap-4 sm:gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(360px,0.9fr)]">
          <div className="grid min-w-0 gap-4 sm:gap-6">
            <MusicResults target={target} />
            <MusicFavorites target={target} />
            <MediaHistory kind="music" target={target} />
          </div>
          <div className="grid min-w-0 gap-4 sm:gap-6">
            <MusicPlayer
              target={target}
              volumeMode="music"
              description={`Acompanhe e controle as músicas reproduzidas em ${mediaTargetLabel(target)}.`}
            />
            <MediaQueue id="music-queue-title" target={target} />
            <MusicPlaylists />
          </div>
        </div>
      </div>
    </div>
  );
}
