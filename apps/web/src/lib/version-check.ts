import { useEffect, useState } from "react";

export interface VersionManifest {
  version: string;
  builtAt?: string;
}

export const CURRENT_BUILD_VERSION: string =
  typeof __APP_BUILD_VERSION__ === "string" ? __APP_BUILD_VERSION__ : "dev";

const MIN_CHECK_INTERVAL_MS = 60_000;
const PERIODIC_CHECK_INTERVAL_MS = 5 * 60_000;

export function isDifferentBuildVersion(
  remoteVersion: string | undefined | null,
  currentVersion: string = CURRENT_BUILD_VERSION,
): boolean {
  if (!remoteVersion || !currentVersion) return false;
  if (remoteVersion === "dev" || currentVersion === "dev") return false;

  return remoteVersion !== currentVersion;
}

export async function fetchVersionManifest(
  fetcher: typeof fetch = fetch,
): Promise<VersionManifest | null> {
  try {
    const response = await fetcher("/version.json", {
      cache: "no-store",
      credentials: "same-origin",
      headers: { Accept: "application/json" },
    });
    if (!response.ok) return null;

    const data = (await response.json()) as unknown;
    if (
      data &&
      typeof data === "object" &&
      "version" in data &&
      typeof (data as { version: unknown }).version === "string"
    ) {
      return data as VersionManifest;
    }

    return null;
  } catch {
    return null;
  }
}

export interface AppVersionState {
  updateAvailable: boolean;
  remoteVersion: string | null;
  chunkError: boolean;
  dismissed: boolean;
  dismiss: () => void;
  reload: () => void;
}

export function useAppVersionCheck(enabled = true): AppVersionState {
  const [remoteVersion, setRemoteVersion] = useState<string | null>(null);
  const [chunkError, setChunkError] = useState(false);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    if (!enabled) return;

    let cancelled = false;
    let lastCheckedAt = 0;

    const runCheck = async (force = false) => {
      if (cancelled || document.visibilityState === "hidden") return;

      const now = Date.now();
      if (!force && now - lastCheckedAt < MIN_CHECK_INTERVAL_MS) return;
      lastCheckedAt = now;

      const manifest = await fetchVersionManifest();
      if (cancelled || !manifest) return;
      if (isDifferentBuildVersion(manifest.version)) {
        setRemoteVersion(manifest.version);
        setDismissed(false);
      }
    };

    const onFocusOrVisible = () => {
      if (document.visibilityState === "visible") {
        void runCheck(false);
      }
    };

    const onOnline = () => void runCheck(true);
    const onPreloadError = (event: Event) => {
      // Prevent Vite's unhandled preload rejection without forcing an uncontrolled reload loop.
      event.preventDefault();
      setChunkError(true);
      setDismissed(false);
      void runCheck(true);
    };

    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);
    window.addEventListener("online", onOnline);
    window.addEventListener("vite:preloadError", onPreloadError);

    const timer = window.setInterval(() => {
      void runCheck(false);
    }, PERIODIC_CHECK_INTERVAL_MS);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
      window.removeEventListener("online", onOnline);
      window.removeEventListener("vite:preloadError", onPreloadError);
    };
  }, [enabled]);

  return {
    updateAvailable: Boolean(remoteVersion) || chunkError,
    remoteVersion,
    chunkError,
    dismissed,
    dismiss: () => setDismissed(true),
    reload: () => window.location.reload(),
  };
}
