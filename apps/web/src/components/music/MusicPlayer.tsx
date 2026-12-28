import type { MediaTarget } from "@soundbot/shared";
import {
  AudioLines,
  ListMusic,
  Pause,
  Play,
  RotateCw,
  Shuffle,
  SkipBack,
  SkipForward,
  Square,
} from "lucide-react";

import { useVideoStatus } from "../../features/video/hooks";
import { type MusicPlayerModel, useMusicPlayer } from "../../hooks/useMusicPlayer";
import { cx } from "../../lib/class-names";
import type { QueueItem } from "../../types/music";
import type { VideoItem, VideoStatus } from "../../types/video";
import { videoStates } from "../../types/video";
import { Button, Panel, SectionHeading } from "../ui";
import { VideoThumbnail } from "../video/VideoThumbnail";
import { MusicElapsed, MusicSeek, MusicVolume, VideoElapsed } from "./MusicControls";

const ctrl = "px-1.5 text-[13px]";
const repeatModes = ["off", "one", "all"] as const;
const transitioningStates = new Set(["resolving", "buffering", "connecting", "stopping"]);

function repeatText(repeat?: "off" | "one" | "all") {
  if (repeat === "one") return "uma";
  if (repeat === "all") return "todas";

  return "desligada";
}

function activeDotTone(videoStatus?: VideoStatus, audioCurrent?: QueueItem | null) {
  if (videoStatus?.currentVideo) {
    if (videoStatus.state === "playing") return "bg-emerald-400";
    if (videoStatus.state === "error") return "bg-rose-400";

    return "bg-amber-400";
  }

  return audioCurrent ? "bg-blue-400" : "bg-slate-600";
}

function activeBadge(videoStatus?: VideoStatus, audioCurrent?: QueueItem | null) {
  if (videoStatus?.currentVideo) {
    const label = (videoStates[videoStatus.state] ?? "VÍDEO").toUpperCase();

    return `${label} · VÍDEO`;
  }

  if (audioCurrent) return `TOCANDO AGORA · ${audioCurrent.musicId ? "MÚSICA" : "SONS"}`;

  return "TOCANDO AGORA";
}

function ActiveMediaCard({
  videoCurrent,
  videoStatus,
  audioCurrent,
}: {
  videoCurrent: VideoItem | null;
  videoStatus?: VideoStatus;
  audioCurrent: QueueItem | null;
}) {
  const title = videoCurrent?.title || audioCurrent?.title || "Nenhuma mídia tocando";
  const isSound = Boolean(audioCurrent && !audioCurrent.musicId);

  return (
    <div className="mb-5 flex items-center gap-4 rounded-xl border border-[#344763] bg-[#1c2940] p-4">
      {videoCurrent ? (
        <VideoThumbnail video={videoCurrent} className="w-[72px] shrink-0" />
      ) : (
        <div className="grid size-11 shrink-0 place-items-center rounded-xl bg-blue-600 text-white">
          {isSound ? <AudioLines size={23} /> : <ListMusic size={23} />}
        </div>
      )}
      <div className="grid min-w-0 gap-0.5">
        <span className="text-[10px] font-extrabold tracking-[0.12em] text-indigo-300">
          {activeBadge(videoStatus, audioCurrent)}
        </span>
        <strong className="truncate text-[17px] text-slate-50">{title}</strong>
        <small className="text-slate-400">
          {videoCurrent ? (
            <VideoElapsed video={videoCurrent} duration={videoStatus?.duration} />
          ) : audioCurrent ? (
            <MusicElapsed current={audioCurrent} />
          ) : (
            "Adicione uma faixa, som ou vídeo para começar"
          )}
        </small>
      </div>
    </div>
  );
}

type VideoStatusModel = ReturnType<typeof useVideoStatus>;

function videoMediaFlags(status: VideoStatus | undefined, busy: boolean, hasQueue: boolean) {
  const state = status?.state ?? "";
  const locked = busy || transitioningStates.has(state);

  return {
    previousDisabled: locked,
    pauseDisabled: busy || state !== "playing",
    resumeDisabled: busy || state !== "paused",
    skipDisabled: locked && !hasQueue,
    stopDisabled: busy || state === "stopping",
  };
}

function mediaTransportFlags(
  model: MusicPlayerModel,
  video: VideoStatusModel,
  videoCurrent: VideoItem | null,
  audioCurrent: QueueItem | null,
) {
  if (videoCurrent) return videoMediaFlags(video.status, video.busy, model.queue.length > 0);

  const hasAudio = Boolean(audioCurrent);
  const paused = Boolean(model.status?.paused);

  return {
    previousDisabled: !hasAudio,
    pauseDisabled: !hasAudio || paused,
    resumeDisabled: !hasAudio || !paused,
    skipDisabled: !hasAudio && model.queue.length === 0,
    stopDisabled: !hasAudio,
  };
}

function MediaTransport({
  model,
  video,
  videoCurrent,
  audioCurrent,
}: {
  model: MusicPlayerModel;
  video: VideoStatusModel;
  videoCurrent: VideoItem | null;
  audioCurrent: QueueItem | null;
}) {
  const flags = mediaTransportFlags(model, video, videoCurrent, audioCurrent);
  const send = (audioAction: string, videoAction: string) => () =>
    videoCurrent ? void video.control(videoAction) : void model.control(audioAction);

  return (
    <div className="grid grid-cols-3 gap-2 sm:grid-cols-5">
      <Button
        variant="secondary"
        className={ctrl}
        disabled={flags.previousDisabled}
        onClick={send("previous", "previous")}
      >
        <SkipBack size={16} /> Anterior
      </Button>
      <Button
        variant="secondary"
        className={ctrl}
        disabled={flags.pauseDisabled}
        onClick={send("pause", "pause")}
      >
        <Pause size={16} /> Pausar
      </Button>
      <Button
        variant="secondary"
        className={ctrl}
        disabled={flags.resumeDisabled}
        onClick={send("resume", "resume")}
      >
        <Play size={16} /> Retomar
      </Button>
      <Button
        variant="secondary"
        className={ctrl}
        disabled={flags.skipDisabled}
        onClick={send("skip", "next")}
      >
        <SkipForward size={16} /> Pular
      </Button>
      <Button
        variant="secondary"
        className={ctrl}
        disabled={flags.stopDisabled}
        onClick={send("stop", "stop")}
      >
        <Square size={14} /> Parar
      </Button>
    </div>
  );
}

function nextRepeatMode(current?: "off" | "one" | "all") {
  const mode = current ?? "off";

  return repeatModes[(repeatModes.indexOf(mode) + 1) % repeatModes.length];
}

function playbackAriaLabel(active: boolean, paused: boolean) {
  if (!active) return "Parado";

  return paused ? "Pausado" : "Reproduzindo";
}

export function MusicPlayer({
  headingId = "music-player-title",
  description = "Controle a mídia transmitida no canal do TeamSpeak.",
  target = "teamspeak",
  volumeMode = "music",
}: {
  headingId?: string;
  description?: string;
  target?: MediaTarget;
  volumeMode?: "music" | "sound";
}) {
  const model = useMusicPlayer(target);
  const video = useVideoStatus();
  const audioCurrent = model.status?.current ?? null;
  const videoCurrent = !audioCurrent ? (video.status?.currentVideo ?? null) : null;
  const active = Boolean(audioCurrent || videoCurrent);
  const isPaused = videoCurrent ? video.status?.state === "paused" : Boolean(model.status?.paused);
  const repeat = videoCurrent ? video.status?.repeat : model.status?.repeat;
  const seekEnabled = videoCurrent ? Boolean(video.status?.seekable) : Boolean(audioCurrent);

  const onRepeat = () => {
    if (videoCurrent) {
      void video.control("repeat", { repeat: nextRepeatMode(video.status?.repeat) });

      return;
    }

    void model.control("repeat");
  };

  const onSeek = (seconds: string) =>
    videoCurrent ? video.control("seek", { position: Number(seconds) }) : model.seek(seconds);

  return (
    <Panel aria-labelledby={headingId}>
      <SectionHeading id={headingId} title="Reprodução" description={description}>
        <span
          className={cx(
            "mt-2 size-2.5 shrink-0 rounded-full",
            activeDotTone(videoCurrent ? video.status : undefined, audioCurrent),
          )}
          aria-label={playbackAriaLabel(active, isPaused)}
        />
      </SectionHeading>
      <ActiveMediaCard
        videoCurrent={videoCurrent}
        videoStatus={video.status}
        audioCurrent={audioCurrent}
      />
      <MediaTransport
        model={model}
        video={video}
        videoCurrent={videoCurrent}
        audioCurrent={audioCurrent}
      />
      <div className="mb-5 mt-3 flex flex-wrap gap-2">
        <Button
          variant="subtle"
          disabled={model.queue.length < 2}
          onClick={() => void model.control("shuffle")}
        >
          <Shuffle size={16} /> Embaralhar
        </Button>
        <Button variant="subtle" disabled={video.busy} onClick={onRepeat}>
          <RotateCw size={16} /> Repetição: {repeatText(repeat)}
        </Button>
      </div>
      <div className="grid gap-5 border-t border-[#2d3b50] pt-5 sm:grid-cols-[minmax(0,1fr)_minmax(130px,165px)]">
        <MusicVolume target={target} mode={volumeMode} />
        <MusicSeek enabled={seekEnabled} seek={onSeek} inputId={`${headingId}-seek`} />
      </div>
    </Panel>
  );
}
