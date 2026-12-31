import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { UpdateAvailableBanner } from "../../src/components/UpdateAvailableBanner";
import { fetchVersionManifest, isDifferentBuildVersion } from "../../src/lib/version-check";

describe("frontend build version check and update banner", () => {
  it("detects forward deploy and rollback versions while ignoring dev builds", () => {
    expect(isDifferentBuildVersion("abc123-2", "abc123-1")).toBe(true);
    expect(isDifferentBuildVersion("abc123-1", "abc123-2")).toBe(true);
    expect(isDifferentBuildVersion("abc123-1", "abc123-1")).toBe(false);
    expect(isDifferentBuildVersion("dev", "abc123-1")).toBe(false);
    expect(isDifferentBuildVersion("abc123-1", "dev")).toBe(false);
    expect(isDifferentBuildVersion(null, "abc123-1")).toBe(false);
  });

  it("fetches /version.json with cache: no-store and handles failures gracefully", async () => {
    const okFetch = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ version: "sha-999", builtAt: "2026-12-30T00:00:00Z" }),
    }) as unknown as typeof fetch;

    const manifest = await fetchVersionManifest(okFetch);
    expect(manifest).toEqual({ version: "sha-999", builtAt: "2026-12-30T00:00:00Z" });
    expect(okFetch).toHaveBeenCalledWith(
      "/version.json",
      expect.objectContaining({ cache: "no-store" }),
    );

    const failFetch = vi.fn().mockResolvedValue({ ok: false }) as unknown as typeof fetch;
    expect(await fetchVersionManifest(failFetch)).toBeNull();
  });

  it("checks /version.json on mount and respects dismiss per version without auto-reloading", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ version: "prod-v2", builtAt: "2026-12-30T00:00:00Z" }),
    });
    vi.stubGlobal("fetch", fetchMock);

    try {
      const user = userEvent.setup();
      render(<UpdateAvailableBanner />);

      // Checks immediately on mount
      expect(fetchMock).toHaveBeenCalledWith(
        "/version.json",
        expect.objectContaining({ cache: "no-store" }),
      );

      const preloadEvent = new Event("vite:preloadError", { cancelable: true });
      window.dispatchEvent(preloadEvent);

      expect(preloadEvent.defaultPrevented).toBe(true);
      expect(await screen.findByTestId("update-available-banner")).toBeInTheDocument();
      expect(screen.getByText(/Nova versão do painel disponível/i)).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: /Adiar atualização/i }));
      expect(screen.queryByTestId("update-available-banner")).not.toBeInTheDocument();

      // Re-checking on online/focus does NOT re-show the same dismissed notice
      window.dispatchEvent(new Event("online"));
      expect(screen.queryByTestId("update-available-banner")).not.toBeInTheDocument();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
