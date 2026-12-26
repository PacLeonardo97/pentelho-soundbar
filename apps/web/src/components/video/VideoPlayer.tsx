import type { VideoMediaTarget } from "@soundbot/shared";
import { useQuery } from "@tanstack/react-query";
import {
  AudioLines,
  Eye,
  Gauge,
  ListMusic,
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
import { type MusicPlayerModel, useMusicPlayer } from "../../hooks/useMusicPlayer";
import { useVideoPlayer, type VideoModel } from "../../hooks/useVideoPlayer";
import { cx } from "../../lib/class-names";
import { mediaTargetLabel } from "../../lib/media-target";
import { videoApi } from "../../lib/video-api";
import { usePlaybackTimeline } from "../../state/playback-timeline";
import type { QueueItem } from "../../types/music";
import type { VideoStatus } from "../../types/video";
import { videoProvider, videoStates, videoTime } from "../../types/video";
import { MusicElapsed } from "../music/MusicControls";
import { Slider } from "../Slider";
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

function statusColor(status?: VideoStatus, audioCurrent?: QueueItem | null, audioPaused?: boolean) {
  if (status?.state === "playing") return "bg-emerald-400";
  if (status?.state === "error") return "bg-rose-400";
  if (status?.currentVideo) return "bg-amber-400";
  if (audioCurrent) return audioPaused ? "bg-amber-400" : "bg-blue-400";

  return "bg-slate-600";
}

function AudioMetadata({
  audioCurrent,
  audioPaused,
}: {
  audioCurrent: QueueItem;
  audioPaused?: boolean;
}) {
  const kind = audioCurrent.musicId ? "MÚSICA" : "SONS";

  return (
    <div className="grid min-w-0 content-center gap-2">
      <span className="text-[10px] font-extrabold tracking-[0.12em] text-indigo-300">
        {audioPaused ? `PAUSADO · ${kind}` : `REPRODUZINDO · ${kind}`}
      </span>
      <strong className="line-clamp-2 text-lg text-slate-50">{audioCurrent.title}</strong>
      <p className="text-xs text-slate-400">
        <MusicElapsed current={audioCurrent} />
      </p>
    </div>
  );
}

function PlayerMetadata({
  status,
  audioCurrent,
  audioPaused,
}: {
  status?: VideoStatus;
  audioCurrent?: QueueItem | null;
  audioPaused?: boolean;
}) {
  const current = status?.currentVideo;
  if (!current && audioCurrent)
    return <AudioMetadata audioCurrent={audioCurrent} audioPaused={audioPaused} />;

  return (
    <div className="grid min-w-0 content-center gap-2">
      <span className="text-[10px] font-extrabold tracking-[0.12em] text-indigo-300">
        {status ? videoStates[status.state]?.toUpperCase() : "CARREGANDO ESTADO"}
      </span>
      <strong className="line-clamp-2 text-lg text-slate-50">
        {current?.title ?? "Nenhuma mídia transmitindo"}
      </strong>
      <p className="text-xs text-slate-400">
        {current
          ? `${videoProvider(current.provider)} · ${status?.resolution || "Resolução indisponível"} · ${status?.fps ?? "—"} FPS`
          : "Escolha um vídeo, música ou som para adicionar à fila."}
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

function PlayerSummary({
  status,
  audioCurrent,
  audioPaused,
}: {
  status?: VideoStatus;
  audioCurrent?: QueueItem | null;
  audioPaused?: boolean;
}) {
  const current = status?.currentVideo;

  return (
    <>
      {status?.simulation && (
        <div className={cx("mb-4 rounded-lg border px-3 py-2 text-xs", videoTone.simulation)}>
          Modo de demonstração: os controles usam dados isolados de desenvolvimento.
        </div>
      )}
      <div className="grid gap-4 rounded-xl border border-[#344763] bg-[#1c2940] p-4 sm:grid-cols-[150px_minmax(0,1fr)]">
        {current ? (
          <VideoThumbnail video={current} className="w-full" />
        ) : audioCurrent ? (
          <div className="grid aspect-video place-items-center rounded-lg bg-[#223252] text-indigo-300">
            {audioCurrent.musicId ? <ListMusic size={34} /> : <AudioLines size={34} />}
          </div>
        ) : (
          <div className="grid aspect-video place-items-center rounded-lg bg-[#253657] text-sm text-slate-400">
            Sem mídia
          </div>
        )}
        <PlayerMetadata status={status} audioCurrent={audioCurrent} audioPaused={audioPaused} />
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
      <div className="mb-2 flex justify-between gap-4 text-xs text-slate-400 tabular-nums">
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

function audioTransportFlags(audio: MusicPlayerModel, busy: boolean, audioCurrent: QueueItem) {
  const paused = Boolean(audio.status?.paused);

  return {
    audioCurrent,
    previousDisabled: busy,
    pauseDisabled: paused,
    resumeDisabled: !paused,
    nextDisabled: busy,
    stopDisabled: busy,
  };
}

function videoTransportFlags(model: VideoModel, audio: MusicPlayerModel, queueLength: number) {
  const status = model.status;
  const videoActive = Boolean(status?.currentVideo);
  const audioCurrent = !videoActive ? (audio.status?.current ?? null) : null;
  if (audioCurrent) return audioTransportFlags(audio, model.busy, audioCurrent);

  const state = status?.state ?? "";
  const transitioning = ["resolving", "buffering", "connecting", "stopping"].includes(state);

  return {
    audioCurrent: null as QueueItem | null,
    previousDisabled: model.busy || transitioning,
    pauseDisabled: !videoActive || state !== "playing" || model.busy,
    resumeDisabled: !videoActive || state !== "paused" || model.busy,
    nextDisabled: model.busy || transitioning || (!videoActive && queueLength === 0),
    stopDisabled: !videoActive || model.busy || state === "stopping",
  };
}

function TransportControls({
  model,
  audio,
  target,
}: {
  model: VideoModel;
  audio: MusicPlayerModel;
  target: VideoMediaTarget;
}) {
  const { queue } = useVideoQueue(target);
  const flags = videoTransportFlags(model, audio, queue.length);
  const dispatch = (videoAction: string, audioAction: string) => () =>
    flags.audioCurrent ? void audio.control(audioAction) : void model.control(videoAction);

  return (
    <div className="mt-5 grid grid-cols-2 gap-2 sm:grid-cols-5">
      <Button
        variant="secondary"
        className={controlClass}
        disabled={flags.previousDisabled}
        onClick={dispatch("previous", "previous")}
      >
        <SkipBack size={16} /> Anterior
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={flags.pauseDisabled}
        onClick={dispatch("pause", "pause")}
      >
        <Pause size={16} /> Pausar
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={flags.resumeDisabled}
        onClick={dispatch("resume", "resume")}
      >
        <Play size={16} /> Retomar
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={flags.nextDisabled}
        onClick={dispatch("next", "skip")}
      >
        <SkipForward size={16} /> Próximo
      </Button>
      <Button
        variant="secondary"
        className={controlClass}
        disabled={flags.stopDisabled}
        onClick={dispatch("stop", "stop")}
      >
        <Square size={14} /> Parar
      </Button>
    </div>
  );
}

function PlaybackOptions({
  model,
  audio,
  target,
}: {
  model: VideoModel;
  audio: MusicPlayerModel;
  target: VideoMediaTarget;
}) {
  const { queue } = useVideoQueue(target);
  const states = ["off", "one", "all"] as const;
  const audioOnly = !model.status?.currentVideo && Boolean(audio.status?.current);
  const repeat = audioOnly ? (audio.status?.repeat ?? "off") : (model.status?.repeat ?? "off");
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
          if (audioOnly) {
            void audio.control("repeat");

            return;
          }

          const next = states[(states.indexOf(repeat) + 1) % states.length];
          void model.control("repeat", { repeat: next });
        }}
      >
        <Repeat size={16} /> Repetição: {repeatLabel}
      </Button>
    </div>
  );
}

function PlayerSliders({ model, target }: { model: VideoModel; target: VideoMediaTarget }) {
  const status = model.status;
  const { snapshot, tick } = usePosition();
  const savedVolume =
    useQuery({
      queryKey: ["/videos/player"],
      queryFn: ({ signal }) => videoApi.player(signal),
      select: (value) => value.volumesByTarget?.[target] ?? value.volume,
      staleTime: 15000,
    }).data ?? 50;
  const [seekDraft, setSeek] = useState<number | null>(null);
  const [volumeDraftState, setVolumeDraftState] = useState<{
    target: VideoMediaTarget;
    value: number;
  } | null>(null);
  const volumeDraft = volumeDraftState?.target === target ? volumeDraftState.value : null;
  const seek =
    seekDraft ?? (tick?.id === status?.currentVideo?.id ? (tick?.position ?? snapshot) : snapshot);
  const volume = volumeDraft ?? savedVolume;
  async function commit(kind: "seek" | "volume") {
    const draft = kind === "seek" ? seekDraft : volumeDraft;
    if (draft === null || model.busy) return;
    if (
      await model.control(kind, kind === "seek" ? { position: draft } : { volume: draft, target })
    ) {
      if (kind === "seek") setSeek((current) => (current === draft ? null : current));
      else
        setVolumeDraftState((current) =>
          current && current.target === target && current.value === draft ? null : current,
        );
    }
  }

  return (
    <div className="mt-5 grid gap-5 border-t border-[#2d3b50] pt-5">
      <div className="grid gap-2">
        <span id="video-seek-label" className="flex justify-between text-sm text-slate-300">
          Posição <strong className="tabular-nums">{videoTime(seek)}</strong>
        </span>
        <Slider
          aria-labelledby="video-seek-label"
          min={0}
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
            <Volume2 size={16} /> Volume ({mediaTargetLabel(target)})
          </span>
          <strong className="tabular-nums">{volume}%</strong>
        </span>
        <Slider
          aria-labelledby="video-volume-label"
          min={0}
          max={100}
          value={volume}
          disabled={model.busy}
          onChange={(event) => setVolumeDraftState({ target, value: Number(event.target.value) })}
          onPointerUp={() => void commit("volume")}
          onKeyUp={() => void commit("volume")}
        />
      </div>
    </div>
  );
}

function VideoStreamStats({ status }: { status: VideoStatus }) {
  const current = status.currentVideo;
  if (!current) return null;

  return (
    <div
      className="mt-3 grid grid-cols-3 gap-2 text-xs text-slate-400"
      aria-label="Informações da transmissão de vídeo"
    >
      <span>Origem: {videoProvider(current.provider)}</span>
      <span>Estado: {videoStates[status.state]}</span>
      <span>{status.resolution || "Resolução padrão"}</span>
      <span>{status.fps} FPS</span>
      <span>{status.bitrateKbps} kbps</span>
      <span>{status.seekable ? "Avanço livre" : "Fluxo contínuo"}</span>
      {status.duration && status.duration > 0 ? (
        <span>Duração: {videoTime(status.duration)}</span>
      ) : null}
    </div>
  );
}

export function VideoPlayer({ target = "teamspeak" }: { target?: VideoMediaTarget }) {
  const model = useVideoPlayer(target);
  const audio = useMusicPlayer(target);
  const audioCurrent = !model.status?.currentVideo ? (audio.status?.current ?? null) : null;

  return (
    <Panel aria-labelledby="video-player-title">
      <SectionHeading
        id="video-player-title"
        title="Reprodução atual"
        description={`Controle a transmissão ativa em ${mediaTargetLabel(target)}.`}
      >
        <span
          className={cx(
            "mt-2 size-2.5 shrink-0 rounded-full",
            statusColor(model.status, audioCurrent, audio.status?.paused),
          )}
        />
      </SectionHeading>
      <PlayerSummary
        status={model.status}
        audioCurrent={audioCurrent}
        audioPaused={audio.status?.paused}
      />
      {model.status?.currentVideo?.provider === "torrent" ? (
        <TorrentStats videoId={model.status.currentVideo.id} />
      ) : (
        model.status?.currentVideo && <VideoStreamStats status={model.status} />
      )}
      <Progress status={model.status} />
      <TransportControls model={model} audio={audio} target={target} />
      <PlaybackOptions model={model} audio={audio} target={target} />
      <PlayerSliders model={model} target={target} />
    </Panel>
  );
}
