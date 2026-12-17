import { useQuery } from "@tanstack/react-query";
import { LoaderCircle, Music2 } from "lucide-react";
import { useState } from "react";

import { LocalListenControls } from "../../components/nowPlaying/LocalListenControls";
import { NowPlayingDebugPanel } from "../../components/nowPlaying/NowPlayingDebugPanel";
import { NowPlayingMedia } from "../../components/nowPlaying/NowPlayingMedia";
import { NowPlayingMetadata } from "../../components/nowPlaying/NowPlayingMetadata";
import { NowPlayingProgress } from "../../components/nowPlaying/NowPlayingProgress";
import { Alert, Button, Empty, PageHeader, Panel } from "../../components/ui";
import { useLocalAudioPreferences } from "../../features/now-playing/local-volume";
import { nowPlayingQueryOptions } from "../../features/now-playing/queries";
import { useNowPlayingPlayback } from "../../features/now-playing/useNowPlayingPlayback";
import { DEBUG } from "../../lib/api";

export function NowPlaying() {
  const query = useQuery(nowPlayingQueryOptions());
  const [listening, setListening] = useState(false);
  const { preferences, setVolume, toggleMute } = useLocalAudioPreferences();
  const playback = useNowPlayingPlayback({ snapshot: query.data, listening, preferences });
  const snapshot = query.data;
  const supported = snapshot?.transport?.kind !== "unsupported";

  return (
    <div className="grid gap-4 pb-7 sm:gap-6">
      <PageHeader
        title="Agora tocando"
        description="Acompanhe a reprodução do bot e ouça localmente sem alterar o TeamSpeak."
      />

      {DEBUG && <NowPlayingDebugPanel />}

      {query.isError && (
        <Alert>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <span>
              {query.error instanceof Error
                ? query.error.message
                : "Não foi possível atualizar a reprodução atual."}
            </span>
            <Button type="button" variant="secondary" onClick={() => void query.refetch()}>
              Tentar novamente
            </Button>
          </div>
        </Alert>
      )}

      {snapshot?.state === "error" && snapshot.error && (
        <Alert>
          <span>{snapshot.error}</span>
        </Alert>
      )}

      {query.isPending && !snapshot ? (
        <Panel>
          <div className="grid min-h-56 place-items-center text-center" role="status">
            <div className="grid justify-items-center gap-3 text-slate-400">
              <LoaderCircle size={30} className="motion-safe:animate-spin" aria-hidden="true" />
              <span>Carregando a reprodução atual…</span>
            </div>
          </div>
        </Panel>
      ) : snapshot?.active ? (
        <Panel className="overflow-hidden" aria-labelledby="now-playing-content-title">
          <h2 id="now-playing-content-title" className="sr-only">
            Mídia reproduzida pelo bot
          </h2>
          <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1.2fr)_minmax(280px,0.8fr)]">
            <NowPlayingMedia
              snapshot={snapshot}
              audioRef={playback.audioRef}
              videoRef={playback.videoRef}
              listening={listening}
              playbackState={playback.status.state}
              playbackMessage={playback.status.message}
            />
            <NowPlayingMetadata snapshot={snapshot} />
          </div>
          <div className="mt-6 border-t border-[#2a3547] pt-5">
            <NowPlayingProgress positionMs={snapshot.positionMs} durationMs={snapshot.durationMs} />
          </div>
        </Panel>
      ) : snapshot ? (
        <Panel>
          <Empty>
            <div className="grid justify-items-center gap-3">
              <Music2 size={30} className="text-slate-500" aria-hidden="true" />
              <strong className="text-base text-slate-200">Nenhuma mídia sendo reproduzida</strong>
              <p className="max-w-md text-sm">
                Quando o bot iniciar uma música, som ou vídeo, os detalhes aparecerão aqui
                automaticamente.
              </p>
            </div>
          </Empty>
        </Panel>
      ) : null}

      <LocalListenControls
        active={Boolean(snapshot?.active)}
        hasTransport={Boolean(snapshot?.transport)}
        mediaState={snapshot?.state ?? "idle"}
        supported={supported}
        listening={listening}
        onListeningChange={setListening}
        volume={preferences.volume}
        muted={preferences.muted}
        onVolumeChange={setVolume}
        onToggleMute={toggleMute}
        playbackState={playback.status.state}
        playbackMessage={playback.status.message}
        onRetry={playback.retry}
      />

      <div className="flex flex-wrap justify-between gap-2 text-xs text-slate-500" role="status">
        <span>Atualização automática a cada 2 segundos.</span>
        <span>
          {query.isFetching ? "Sincronizando…" : "Sincronizado com o estado mais recente."}
        </span>
      </div>
    </div>
  );
}
