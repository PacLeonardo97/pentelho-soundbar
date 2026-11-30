import { create } from "zustand";

type Tick = { id: string; position: number; receivedAt: number } | null;
type Timeline = {
  music: Tick;
  video: Tick;
  musicTick: (id: string, position: number) => void;
  videoTick: (id: string, position: number) => void;
};
/** Only ephemeral stream ticks live here. Entities and fetched snapshots stay in Query. */
export const usePlaybackTimeline = create<Timeline>((set) => ({
  music: null,
  video: null,
  musicTick: (id, position) =>
    set((state) =>
      state.music?.id === id && state.music.position === position
        ? state
        : { music: { id, position, receivedAt: Date.now() } },
    ),
  videoTick: (id, position) =>
    set((state) =>
      state.video?.id === id && state.video.position === position
        ? state
        : { video: { id, position, receivedAt: Date.now() } },
    ),
}));
