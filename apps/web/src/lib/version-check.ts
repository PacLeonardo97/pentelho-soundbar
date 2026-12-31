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
  manifestUrl = "/version.json",
): Promise<VersionManifest | null> {
  try {
    const response = await fetcher(manifestUrl, {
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

export function useAppVersionCheck(enabled = true, manifestUrl = "/version.json"): AppVersionState {
  const [remoteVersion, setRemoteVersion] = useState<string | null>(null);
  const [chunkError, setChunkError] = useState(false);
  const [dismissedVersion, setDismissedVersion] = useState<string | null>(null);

  useEffect(() => {
    if (!enabled) return;

    let cancelled = false;
    let lastCheckedAt = 0;

    const runCheck = async (force = false) => {
      if (cancelled || document.visibilityState === "hidden") return;

      const now = Date.now();
      if (!force && now - lastCheckedAt < MIN_CHECK_INTERVAL_MS) return;
      lastCheckedAt = now;

      const manifest = await fetchVersionManifest(fetch, manifestUrl);
      if (cancelled || !manifest) return;
      if (isDifferentBuildVersion(manifest.version)) {
        setRemoteVersion(manifest.version);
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
      setDismissedVersion(null);
      void runCheck(true);
    };

    // Check immediately on mount so stale tabs detect a deploy right away.
    void runCheck(true);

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
  }, [enabled, manifestUrl]);

  const activeKey = remoteVersion ?? (chunkError ? "__chunk_error__" : null);
  const dismissed = activeKey !== null && dismissedVersion === activeKey;

  return {
    updateAvailable: activeKey !== null,
    remoteVersion,
    chunkError,
    dismissed,
    dismiss: () => setDismissedVersion(activeKey),
    reload: () => window.location.reload(),
  };
}
