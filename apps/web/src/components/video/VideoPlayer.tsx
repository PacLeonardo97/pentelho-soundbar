import { useQuery } from "@tanstack/react-query";
import {
  Eye,
  Gauge,
  Pause,
  Play,
  Repeat,
  Shuffle,
  SkipBack,
  SkipForward,
  Square,
  Volume2,
} from "lucide-react";
import { useState } from "react";

import { useVideoQueue } from "../../features/video/hooks";
import { useVideoPlayer, type VideoModel } from "../../hooks/useVideoPlayer";
import { cx } from "../../lib/class-names";
import { videoApi } from "../../lib/video-api";
import { usePlaybackTimeline } from "../../state/playback-timeline";
import type { VideoStatus } from "../../types/video";
import { videoProvider, videoStates, videoTime } from "../../types/video";
import { Button, Panel, SectionHeading } from "../ui";
import { videoTone } from "../ui-styles";
import { TorrentStats } from "./TorrentStats";
import { VideoThumbnail } from "./VideoThumbnail";

function usePosition() {
  const snapshot = useQuery({
    queryKey: ["/videos/player"],
    queryFn: ({ signal }) => videoApi.player(signal),
    select: (value) => ({ position: value.position, receivedAt: value.receivedAt }),
    staleTime: 15000,
  });
  const tick = usePlaybackTimeline((state) => state.video);

  return {
    snapshot: snapshot.data?.position ?? 0,
    tick: tick && tick.receivedAt >= (snapshot.data?.receivedAt ?? 0) ? tick : null,
  };
}

const controlClass = "px-2 text-xs";

function statusColor(status?: VideoStatus) {
  if (status?.state === "playing") return "bg-emerald-400";
  if (status?.state === "error") return "bg-rose-400";

  return status?.currentVideo ? "bg-amber-400" : "bg-slate-600";
}

function PlayerMetadata({ status }: { status?: VideoStatus }) {
  const current = status?.currentVideo;

  return (
    <div className="grid min-w-0 content-center gap-2">
      <span className="text-[10px] font-extrabold tracking-[0.12em] text-indigo-300">
        {status ? videoStates[status.state]?.toUpperCase() : "CARREGANDO ESTADO"}
      </span>
      <strong className="line-clamp-2 text-lg text-slate-50">
        {current?.title ?? "Nenhum vídeo transmitindo"}
      </strong>
      <p className="text-xs text-slate-400">
        {current
          ? `${videoProvider(current.provider)} · ${status?.resolution || "Resolução indisponível"} · ${status?.fps ?? "—"} FPS`
          : "Escolha um vídeo ou adicione itens à fila."}
      </p>
      <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-slate-400">
        <span className="flex items-center gap-1.5">
          <Gauge size={14} /> {status?.bitrateKbps ?? "—"} kbps
        </span>
        {status?.viewers !== null && status?.viewers !== undefined && (
          <span className="flex items-center gap-1.5">
            <Eye size={14} /> {status.viewers} espectadores
          </span>
        )}
      </div>
    </div>
  );
}

function PlayerSummary({ status }: { status?: VideoStatus }) {
  const current = status?.currentVideo;

  return (
    <>
      {status?.simulation && (
        <div className={cx("mb-4 rounded-lg border px-3 py-2 text-xs", videoTone.simulation)}>
          Modo de preview: os controles usam dados isolados de desenvolvimento.
        </div>
      )}
      <div className="grid gap-4 rounded-xl border border-[#344763] bg-[#1c2940] p-4 sm:grid-cols-[150px_minmax(0,1fr)]">
        {current ? (
          <VideoThumbnail video={current} className="w-full" />
        ) : (
          <div className="grid aspect-video place-items-center rounded-lg bg-[#253657] text-sm text-slate-500">
            Sem vídeo
          </div>
        )}
        <PlayerMetadata status={status} />
      </div>
      {status?.error && (
        <p className="mt-3 rounded-lg border border-rose-800 bg-rose-950/50 px-3 py-2 text-sm text-rose-200">
          {status.error}
        </p>
      )}
    </>
  );
}

function Progress({ status }: { status?: VideoStatus }) {
  const { snapshot, tick } = usePosition();
  const position = tick?.id === status?.currentVideo?.id ? (tick?.position ?? snapshot) : snapshot;
  const progress =
    status?.duration && status.duration > 0
      ? Math.min(100, Math.round((position / status.duration) * 100))
      : 0;

  return (
    <div className="mt-5">
      <div className="mb-2 flex justify-between gap-4 text-xs text-slate-400">
        <span>{videoTime(position)}</span>
        <span>{videoTime(status?.duration ?? 0)}</span>
      </div>
      <div className="h-2 overflow-hidden rounded-full bg-slate-700">
        <div
          className="h-full rounded-full bg-blue-500 transition-[width]"
          style={{ width: `${progress}%` }}
        />
      </div>
    </div>
  );
}

function TransportControls({ model }: { model: VideoModel }) {
  const { queue } = useVideoQueue();
  const status = model.status;
  const active = Boolean(status?.currentVideo);
  const transitioning = ["resolving", "buffering", "connecting", "stopping"].includes(
    status?.state ?? "",
  );

  return (
    <div className="mt-5 grid grid-cols-2 gap-2 sm:grid-cols-5">
      <Button
        variant="secondary"
        className={controlClass}
        disabled={model.busy || transitioning}
        onClick={() => void model.control("previous")}
      >
        <SkipBack size={16} /> Anterior
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={!active || status?.state !== "playing" || model.busy}
        onClick={() => void model.control("pause")}
      >
        <Pause size={16} /> Pausar
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={!active || status?.state !== "paused" || model.busy}
        onClick={() => void model.control("resume")}
      >
        <Play size={16} /> Retomar
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={model.busy || transitioning || (!active && queue.length === 0)}
        onClick={() => void model.control("next")}
      >
        <SkipForward size={16} /> Próximo
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={!active || model.busy || status?.state === "stopping"}
        onClick={() => void model.control("stop")}
      >
        <Square size={14} /> Parar
      </Button>
    </div>
  );
}

function PlaybackOptions({ model }: { model: VideoModel }) {
  const { queue } = useVideoQueue();
  const states = ["off", "one", "all"] as const;
  const repeat = model.status?.repeat ?? "off";
  const repeatLabel = repeat === "one" ? "uma" : repeat === "all" ? "todas" : "desligada";

  return (
    <div className="mt-3 flex flex-wrap gap-2">
      <Button
        variant="subtle"
        disabled={model.busy || queue.length < 2}
        onClick={() => void model.control("shuffle")}
      >
        <Shuffle size={16} /> Embaralhar
      </Button>
      <Button
        variant="subtle"
        disabled={model.busy}
        onClick={() => {
          const next = states[(states.indexOf(repeat) + 1) % states.length];
          void model.control("repeat", { repeat: next });
        }}
      >
        <Repeat size={16} /> Repetição: {repeatLabel}
      </Button>
    </div>
  );
}

function PlayerSliders({ model }: { model: VideoModel }) {
  const status = model.status;
  const { snapshot, tick } = usePosition();
  const savedVolume =
    useQuery({
      queryKey: ["/videos/player"],
      queryFn: ({ signal }) => videoApi.player(signal),
      select: (value) => value.volume,
      staleTime: 15000,
    }).data ?? 50;
  const [seekDraft, setSeek] = useState<number | null>(null);
  const [volumeDraft, setVolume] = useState<number | null>(null);
  const seek =
    seekDraft ?? (tick?.id === status?.currentVideo?.id ? (tick?.position ?? snapshot) : snapshot);
  const volume = volumeDraft ?? savedVolume;
  async function commit(kind: "seek" | "volume") {
    const draft = kind === "seek" ? seekDraft : volumeDraft;
    if (draft === null || model.busy) return;
    if (await model.control(kind, kind === "seek" ? { position: draft } : { volume: draft })) {
      if (kind === "seek") setSeek((current) => (current === draft ? null : current));
      else setVolume((current) => (current === draft ? null : current));
    }
  }

  return (
    <div className="mt-5 grid gap-5 border-t border-[#2d3b50] pt-5">
      <div className="grid gap-2">
        <span id="video-seek-label" className="flex justify-between text-sm text-slate-300">
          Posição <strong>{videoTime(seek)}</strong>
        </span>
        <input
          aria-labelledby="video-seek-label"
          className={videoTone.range}
          type="range"
          min="0"
          max={status?.duration ?? 0}
          value={seek}
          disabled={!status?.currentVideo || !status.seekable || !status.duration}
          onChange={(event) => setSeek(Number(event.target.value))}
          onPointerUp={() => void commit("seek")}
          onKeyUp={() => void commit("seek")}
        />
      </div>
      <div className="grid gap-2">
        <span id="video-volume-label" className="flex justify-between text-sm text-slate-300">
          <span className="flex items-center gap-2">
            <Volume2 size={16} /> Volume
          </span>
          <strong>{volume}%</strong>
        </span>
        <input
          aria-labelledby="video-volume-label"
          className={videoTone.range}
          type="range"
          min="0"
          max="100"
          value={volume}
          disabled={model.busy}
          onChange={(event) => setVolume(Number(event.target.value))}
          onPointerUp={() => void commit("volume")}
          onKeyUp={() => void commit("volume")}
        />
      </div>
    </div>
  );
}

export function VideoPlayer() {
  const model = useVideoPlayer();

  return (
    <Panel aria-labelledby="video-player-title">
      <SectionHeading
        id="video-player-title"
        title="Player atual"
        description="Controle remoto da transmissão no cliente oficial do TeamSpeak 6."
      >
        <span className={cx("mt-2 size-2.5 shrink-0 rounded-full", statusColor(model.status))} />
      </SectionHeading>
      <PlayerSummary status={model.status} />
      {model.status?.currentVideo?.provider === "torrent" && (
        <TorrentStats videoId={model.status.currentVideo.id} />
      )}
      <Progress status={model.status} />
      <TransportControls model={model} />
      <PlaybackOptions model={model} />
      <PlayerSliders model={model} />
    </Panel>
  );
}
