import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { useMusicVolume } from "../../hooks/useMusicPlayer";
import { videoApi } from "../../lib/video-api";
import { usePlaybackTimeline } from "../../state/playback-timeline";
import type { PlaybackStatus, QueueItem } from "../../types/music";
import type { VideoItem } from "../../types/video";
import { videoProvider, videoTime } from "../../types/video";
import { Button } from "../ui";
import { field, labelText } from "../ui-styles";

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

export function MusicVolume() {
  const { commitMusicVolume: commit } = useMusicVolume();
  const saved = useApi<PlaybackStatus, number>("/playback/status", (s) => s.musicVolume).data ?? 20;
  const [draft, setDraft] = useState<number | null>(null);
  const value = draft ?? saved;
  const submitting = useRef(false);
  async function submit() {
    if (draft === null || submitting.current) return;
    submitting.current = true;
    if (await commit(draft)) setDraft((current) => (current === draft ? null : current));
    submitting.current = false;
  }

  return (
    <label className="grid min-w-0 gap-3">
      <span className="flex justify-between gap-2.5 text-sm text-slate-300">
        Volume da música <strong>{value}%</strong>
      </span>
      <input
        className="w-full accent-blue-500"
        type="range"
        min="0"
        max="100"
        value={value}
        onChange={(event) => setDraft(Number(event.target.value))}
        onPointerUp={() => void submit()}
        onKeyUp={() => void submit()}
        onBlur={() => void submit()}
      />
    </label>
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
      className="grid gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <label htmlFor={inputId} className={labelText}>
        Ir para segundo
      </label>
      <div className="flex gap-2">
        <form.AppField name="seconds">
          {(fieldApi) => (
            <fieldApi.TextInput id={inputId} className={field} type="number" min="0" />
          )}
        </form.AppField>
        <Button type="submit" disabled={!enabled}>
          Ir
        </Button>
      </div>
    </form>
  );
}
