import { z } from "zod";

export const FLOATING_PLAYER_STORAGE_KEY = "soundbot:floating-player:v1";

const LEGACY_AUDIO_STORAGE_KEY = "soundbot:now-playing:local-audio";

export const FLOATING_CORNERS = ["top-left", "top-right", "bottom-right", "bottom-left"] as const;

export type FloatingCorner = (typeof FLOATING_CORNERS)[number];

export const FLOATING_SIZES = ["compact", "medium", "large"] as const;

export type FloatingSize = (typeof FLOATING_SIZES)[number];

const preferencesSchema = z.object({
  version: z.literal(1),
  corner: z.enum(FLOATING_CORNERS),
  size: z.enum(FLOATING_SIZES),
  minimized: z.boolean(),
  volume: z.number().min(0).max(100),
  muted: z.boolean(),
  lastAudibleVolume: z.number().min(1).max(100),
});

export type FloatingPlayerPreferences = z.infer<typeof preferencesSchema>;

export const DEFAULT_FLOATING_PREFERENCES: FloatingPlayerPreferences = {
  version: 1,
  corner: "bottom-right",
  size: "medium",
  minimized: false,
  volume: 70,
  muted: false,
  lastAudibleVolume: 70,
};

export function clampLocalVolume(value: number): number {
  return Number.isFinite(value) ? Math.min(100, Math.max(0, Math.round(value))) : 70;
}

export function nextCorner(current: FloatingCorner): FloatingCorner {
  const index = FLOATING_CORNERS.indexOf(current);

  return FLOATING_CORNERS[(index + 1) % FLOATING_CORNERS.length] ?? "bottom-right";
}

export function nextSize(current: FloatingSize): FloatingSize {
  const index = FLOATING_SIZES.indexOf(current);

  return FLOATING_SIZES[(index + 1) % FLOATING_SIZES.length] ?? "medium";
}

/**
 * Computes the nearest screen corner given a widget center point and viewport dimensions.
 */
export function snapToCorner(
  centerX: number,
  centerY: number,
  viewportWidth: number,
  viewportHeight: number,
): FloatingCorner {
  const vertical = centerY < viewportHeight / 2 ? "top" : "bottom";
  const horizontal = centerX < viewportWidth / 2 ? "left" : "right";

  return `${vertical}-${horizontal}`;
}

function readLegacyAudioPreferences(): Partial<FloatingPlayerPreferences> {
  try {
    const raw = localStorage.getItem(LEGACY_AUDIO_STORAGE_KEY);
    if (!raw) return {};

    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return {};

    const volume =
      "volume" in parsed && typeof parsed.volume === "number"
        ? clampLocalVolume(parsed.volume)
        : DEFAULT_FLOATING_PREFERENCES.volume;
    const muted = "muted" in parsed && parsed.muted === true;
    const lastAudibleVolume =
      "lastAudibleVolume" in parsed && typeof parsed.lastAudibleVolume === "number"
        ? Math.max(1, clampLocalVolume(parsed.lastAudibleVolume))
        : Math.max(1, volume || DEFAULT_FLOATING_PREFERENCES.lastAudibleVolume);

    return { volume, muted, lastAudibleVolume };
  } catch {
    return {};
  }
}

export function readFloatingPreferences(): FloatingPlayerPreferences {
  try {
    const raw = localStorage.getItem(FLOATING_PLAYER_STORAGE_KEY);
    if (!raw) {
      return {
        ...DEFAULT_FLOATING_PREFERENCES,
        ...readLegacyAudioPreferences(),
      };
    }

    const parsed: unknown = JSON.parse(raw);
    const validated = preferencesSchema.safeParse(parsed);
    if (validated.success) {
      return {
        ...validated.data,
        volume: clampLocalVolume(validated.data.volume),
        lastAudibleVolume: Math.max(1, clampLocalVolume(validated.data.lastAudibleVolume)),
      };
    }

    return DEFAULT_FLOATING_PREFERENCES;
  } catch {
    return DEFAULT_FLOATING_PREFERENCES;
  }
}

export function writeFloatingPreferences(preferences: FloatingPlayerPreferences): void {
  try {
    localStorage.setItem(FLOATING_PLAYER_STORAGE_KEY, JSON.stringify(preferences));
  } catch {
    // Storage may be disabled in private browsing or restricted contexts.
  }
}
