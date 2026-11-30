import { create } from "zustand";

type Search = { query: string; provider: string; playlistId?: string } | null;
type FeatureUI = {
  musicError: string;
  videoError: string;
  videoNotice: string;
  musicSearch: Search;
  playlistId: string;
  setMusicError: (value: string) => void;
  setVideoError: (value: string) => void;
  setVideoNotice: (value: string) => void;
  setMusicSearch: (value: Search) => void;
  setPlaylistId: (value: string) => void;
};
export const useFeatureUI = create<FeatureUI>((set) => ({
  musicError: "",
  videoError: "",
  videoNotice: "",
  musicSearch: null,
  playlistId: "",
  setMusicError: (musicError) => set({ musicError }),
  setVideoError: (videoError) => set({ videoError }),
  setVideoNotice: (videoNotice) => set({ videoNotice }),
  setMusicSearch: (musicSearch) => set({ musicSearch }),
  setPlaylistId: (playlistId) => set({ playlistId }),
}));
