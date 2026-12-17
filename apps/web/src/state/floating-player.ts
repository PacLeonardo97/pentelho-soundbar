import { create } from "zustand";

import {
  clampLocalVolume,
  type FloatingCorner,
  type FloatingPlayerPreferences,
  type FloatingSize,
  nextCorner,
  nextSize,
  readFloatingPreferences,
  writeFloatingPreferences,
} from "../features/now-playing/preferences";

interface FloatingPlayerStore {
  preferences: FloatingPlayerPreferences;
  /** Session ID explicitly closed by the user; never persisted to localStorage. */
  dismissedSessionId: string | null;
  /** Whether the user opted in to local playback for the current session; never persisted. */
  listening: boolean;
  setCorner: (corner: FloatingCorner) => void;
  cycleCorner: () => void;
  setSize: (size: FloatingSize) => void;
  cycleSize: () => void;
  setMinimized: (minimized: boolean) => void;
  toggleMinimized: () => void;
  setVolume: (value: number) => void;
  toggleMute: () => void;
  setListening: (listening: boolean) => void;
  dismissSession: (sessionId: string) => void;
  restoreSession: () => void;
  resetFromStorage: () => void;
}

function persist(next: FloatingPlayerPreferences): FloatingPlayerPreferences {
  writeFloatingPreferences(next);

  return next;
}

export const useFloatingPlayerStore = create<FloatingPlayerStore>((set) => ({
  preferences: readFloatingPreferences(),
  dismissedSessionId: null,
  listening: false,

  setCorner: (corner) =>
    set((state) => ({
      preferences: persist({ ...state.preferences, corner }),
    })),

  cycleCorner: () =>
    set((state) => ({
      preferences: persist({ ...state.preferences, corner: nextCorner(state.preferences.corner) }),
    })),

  setSize: (size) =>
    set((state) => ({
      preferences: persist({ ...state.preferences, size }),
    })),

  cycleSize: () =>
    set((state) => ({
      preferences: persist({ ...state.preferences, size: nextSize(state.preferences.size) }),
    })),

  setMinimized: (minimized) =>
    set((state) => ({
      preferences: persist({ ...state.preferences, minimized }),
    })),

  toggleMinimized: () =>
    set((state) => ({
      preferences: persist({ ...state.preferences, minimized: !state.preferences.minimized }),
    })),

  setVolume: (value) =>
    set((state) => {
      const volume = clampLocalVolume(value);
      const lastAudibleVolume = volume > 0 ? volume : state.preferences.lastAudibleVolume;

      return {
        preferences: persist({ ...state.preferences, volume, lastAudibleVolume }),
      };
    }),

  toggleMute: () =>
    set((state) => {
      const { muted, volume, lastAudibleVolume } = state.preferences;
      if (muted) {
        return {
          preferences: persist({
            ...state.preferences,
            muted: false,
            volume: volume > 0 ? volume : lastAudibleVolume,
          }),
        };
      }

      return {
        preferences: persist({
          ...state.preferences,
          muted: true,
          lastAudibleVolume: volume > 0 ? volume : lastAudibleVolume,
        }),
      };
    }),

  setListening: (listening) => set({ listening }),

  dismissSession: (sessionId) =>
    set({
      dismissedSessionId: sessionId,
      listening: false,
    }),

  restoreSession: () =>
    set((state) => ({
      dismissedSessionId: null,
      preferences: state.preferences.minimized
        ? persist({ ...state.preferences, minimized: false })
        : state.preferences,
    })),

  resetFromStorage: () =>
    set({
      preferences: readFloatingPreferences(),
      dismissedSessionId: null,
      listening: false,
    }),
}));
