import { useEffect, useReducer } from "react";

const STORAGE_KEY = "soundbot:now-playing:local-audio";

export interface LocalAudioPreferences {
  volume: number;
  muted: boolean;
  lastAudibleVolume: number;
}

export type LocalAudioAction = { type: "setVolume"; value: number } | { type: "toggleMute" };

const DEFAULT_PREFERENCES: LocalAudioPreferences = {
  volume: 70,
  muted: false,
  lastAudibleVolume: 70,
};

function clampVolume(value: number): number {
  return Number.isFinite(value) ? Math.min(100, Math.max(0, Math.round(value))) : 70;
}

export function localAudioReducer(
  state: LocalAudioPreferences,
  action: LocalAudioAction,
): LocalAudioPreferences {
  if (action.type === "setVolume") {
    const volume = clampVolume(action.value);

    return {
      ...state,
      volume,
      lastAudibleVolume: volume > 0 ? volume : state.lastAudibleVolume,
    };
  }

  if (state.muted) {
    return {
      ...state,
      muted: false,
      volume: state.volume > 0 ? state.volume : state.lastAudibleVolume,
    };
  }

  return {
    ...state,
    muted: true,
    lastAudibleVolume: state.volume > 0 ? state.volume : state.lastAudibleVolume,
  };
}

function readPreferences(): LocalAudioPreferences {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null");
    if (!stored || typeof stored !== "object") return DEFAULT_PREFERENCES;

    const volume = "volume" in stored && typeof stored.volume === "number" ? stored.volume : 70;
    const lastAudibleVolume =
      "lastAudibleVolume" in stored && typeof stored.lastAudibleVolume === "number"
        ? clampVolume(stored.lastAudibleVolume)
        : volume || 70;

    return {
      volume: clampVolume(volume),
      muted: "muted" in stored && stored.muted === true,
      lastAudibleVolume: lastAudibleVolume || 70,
    };
  } catch {
    return DEFAULT_PREFERENCES;
  }
}

export function useLocalAudioPreferences() {
  const [preferences, dispatch] = useReducer(localAudioReducer, undefined, readPreferences);

  useEffect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(preferences));
    } catch {
      // Local playback still works when storage is unavailable.
    }
  }, [preferences]);

  return {
    preferences,
    setVolume: (value: number) => dispatch({ type: "setVolume", value }),
    toggleMute: () => dispatch({ type: "toggleMute" }),
  };
}
