import type { VideoMediaTarget } from "@soundbot/shared";
import { Upload } from "lucide-react";
import { useState } from "react";

import { VideoNotices } from "../../components/FeatureNotices";
import { Button, PageHeader, Tabs } from "../../components/ui";
import { VideoHistory } from "../../components/video/VideoHistory";
import { VideoLibrary } from "../../components/video/VideoLibrary";
import { VideoPlayer } from "../../components/video/VideoPlayer";
import { VideoQueue } from "../../components/video/VideoQueue";
import { VideoSearch } from "../../components/video/VideoSearch";
import { VideoSearchResults } from "../../components/video/VideoSearchResults";
import { VideoUploadModal } from "../../components/video/VideoUploadModal";
import { videoTargetTabs } from "../../lib/media-target";

export function Videos() {
  const [target, setTarget] = useState<VideoMediaTarget>("teamspeak");
  const [uploadOpen, setUploadOpen] = useState(false);

  return (
    <div className="grid gap-4 pb-7 sm:gap-6">
      <div className="flex flex-wrap items-end justify-between gap-4">
        <PageHeader
          title="Vídeos"
          description="Gerencie a biblioteca e controle as transmissões de vídeo no TeamSpeak, no Discord ou na Web."
        />
        <Button className="mb-6" onClick={() => setUploadOpen(true)}>
          <Upload size={17} /> Enviar vídeo
        </Button>
      </div>
      <Tabs
        value={target}
        items={videoTargetTabs("videos")}
        onChange={setTarget}
        label="Destino de reprodução de vídeos"
      />
      <div
        id={`videos-panel-${target}`}
        role="tabpanel"
        aria-labelledby={`videos-tab-${target}`}
        className="grid gap-4 sm:gap-6"
      >
        <VideoNotices />
        <VideoSearch target={target} />
        <div className="grid items-start gap-4 sm:gap-6 xl:grid-cols-[minmax(0,1.35fr)_minmax(380px,0.9fr)]">
          <div className="grid min-w-0 gap-4 sm:gap-6">
            <VideoSearchResults target={target} />
            <VideoLibrary target={target} />
            <VideoHistory target={target} />
          </div>
          <div className="grid min-w-0 gap-4 sm:gap-6">
            <VideoPlayer target={target} />
            <VideoQueue target={target} />
          </div>
        </div>
      </div>
      {uploadOpen && (
        <VideoUploadModal
          defaultTarget={target}
          onQueued={(chosenTarget) => setTarget(chosenTarget)}
          onClose={() => setUploadOpen(false)}
        />
      )}
    </div>
  );
}
