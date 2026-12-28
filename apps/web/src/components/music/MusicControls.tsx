import type { MediaTarget } from "@soundbot/shared";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { useMusicVolume, useSoundboardVolume } from "../../hooks/useMusicPlayer";
import { mediaTargetLabel } from "../../lib/media-target";
import { videoApi } from "../../lib/video-api";
import { usePlaybackTimeline } from "../../state/playback-timeline";
import type { PlaybackStatus, QueueItem } from "../../types/music";
import type { VideoItem } from "../../types/video";
import { videoProvider, videoTime } from "../../types/video";
import { Slider } from "../Slider";
import { Button } from "../ui";

export function MusicElapsed({ current }: { current: QueueItem }) {
  const snapshot = useApi<PlaybackStatus, { progressMs: number; receivedAt?: number }>(
    "/playback/status",
    (s) => ({ progressMs: s.progressMs, receivedAt: s.receivedAt }),
  ).data;
  const fetched = snapshot?.progressMs ?? 0;
  const tick = usePlaybackTimeline((s) => s.music);
  const value =
    tick?.id === current.id && tick.receivedAt >= (snapshot?.receivedAt ?? 0)
      ? tick.position
      : fetched;
  const seconds = Math.floor(value / 1000);

  return (
    <span className="tabular-nums">{`${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")} · ${current.musicId ? "Música" : "Soundboard"}`}</span>
  );
}

export function VideoElapsed({ video, duration }: { video: VideoItem; duration?: number | null }) {
  const snapshot = useQuery({
    queryKey: ["/videos/player"],
    queryFn: ({ signal }) => videoApi.player(signal),
    select: (value) => ({ position: value.position, receivedAt: value.receivedAt }),
    staleTime: 15000,
  }).data;
  const tick = usePlaybackTimeline((s) => s.video);
  const position =
    tick?.id === video.id && tick.receivedAt >= (snapshot?.receivedAt ?? 0)
      ? tick.position
      : (snapshot?.position ?? 0);
  const total = duration ?? video.duration ?? 0;

  return (
    <span className="tabular-nums">
      {total > 0 ? `${videoTime(position)} / ${videoTime(total)}` : videoTime(position)} · Vídeo (
      {videoProvider(video.provider)})
    </span>
  );
}

export function MusicVolume({
  target = "teamspeak",
  mode = "music",
}: {
  target?: MediaTarget;
  mode?: "music" | "sound";
}) {
  const { commitMusicVolume } = useMusicVolume(target);
  const { commitSoundboardVolume } = useSoundboardVolume(target);
  const commit = mode === "sound" ? commitSoundboardVolume : commitMusicVolume;
  const saved =
    useApi<PlaybackStatus, number>("/playback/status", (s) =>
      mode === "sound"
        ? (s.soundVolumes?.[target] ?? s.volume ?? 50)
        : (s.musicVolumes?.[target] ?? s.musicVolume),
    ).data ?? (mode === "sound" ? 50 : 20);
  const [draftState, setDraftState] = useState<{
    key: string;
    value: number;
  } | null>(null);
  const scopeKey = `${mode}:${target}`;
  const draft = draftState?.key === scopeKey ? draftState.value : null;
  const value = draft ?? saved;
  const submitting = useRef(false);
  async function submit() {
    if (draft === null || submitting.current) return;
    submitting.current = true;
    if (await commit(draft))
      setDraftState((current) =>
        current && current.key === scopeKey && current.value === draft ? null : current,
      );
    submitting.current = false;
  }

  return (
    <>
      <span className="flex justify-between gap-2.5 text-sm text-slate-300">
        {mode === "sound" ? "Volume dos sons" : "Volume da música"} ({mediaTargetLabel(target)}){" "}
        <strong>{value}%</strong>
      </span>
      <Slider
        min={0}
        max={100}
        value={value}
        onChange={(event) => setDraftState({ key: scopeKey, value: Number(event.target.value) })}
        onPointerUp={() => void submit()}
        onKeyUp={() => void submit()}
        onBlur={() => void submit()}
      />
    </>
  );
}

export function MusicSeek({
  enabled,
  seek,
  inputId = "music-seek-seconds",
}: {
  enabled: boolean;
  seek: (value: string) => Promise<unknown>;
  inputId?: string;
}) {
  const form = useAppForm({
    defaultValues: { seconds: "0" },
    validators: {
      onSubmit: z.object({
        seconds: z.string().refine((value) => Number.isFinite(Number(value)) && Number(value) >= 0),
      }),
    },
    onSubmit: ({ value }) => seek(value.seconds).then(() => {}),
  });

  return (
    <form
      className="flex items-center gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <form.AppField name="seconds">
        {(fieldApi) => (
          <fieldApi.TextInput
            id={inputId}
            className="flex-1"
            label="Ir para segundo"
            type="number"
            min="0"
          />
        )}
      </form.AppField>
      <Button type="submit" disabled={!enabled}>
        Ir
      </Button>
    </form>
  );
}
