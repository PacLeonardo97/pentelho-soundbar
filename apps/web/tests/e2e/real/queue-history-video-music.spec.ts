import { loginAsAdmin } from "../fixtures/auth-helpers";
import { createMediaFixtures, type MediaFixtureSet } from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Videos, Unified Queue Isolation, History, Playlists, and Torrent Validation", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test("uploads real MP4 video, validates invalid file, manages playlists, and validates torrent magnets", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/videos/upload", status: [400, 415] });
    guard.expectHttpError({ url: "/api/videos/torrent/resolve", status: 400 });

    await loginAsAdmin(page);

    // 1. Invalid video upload rejected
    const badVideo = await page.request.post("/api/videos/upload", {
      multipart: {
        title: "Invalid",
        file: {
          name: "bad.txt",
          mimeType: "text/plain",
          buffer: media.invalidFileBuffer,
        },
      },
    });
    expect(badVideo.status()).toBeGreaterThanOrEqual(400);
    expect(badVideo.status()).toBeLessThan(500);

    // 2. Real MP4 video upload (if ffmpeg generated the fixture)
    if (media.mp4Buffer) {
      const up = await page.request.post("/api/videos/upload", {
        multipart: {
          title: "E2E Sample Clip",
          description: "Uploaded via real Playwright E2E",
          file: {
            name: "sample-video-2s.mp4",
            mimeType: "video/mp4",
            buffer: media.mp4Buffer,
          },
        },
      });
      expect(up.ok(), `video upload failed: ${await up.text()}`).toBe(true);

      const video = (await up.json()) as { id: string; title: string };

      await page.goto("/videos");
      await expect(page.getByText("E2E Sample Clip")).toBeVisible();

      // Update title and verify persistence
      const patch = await page.request.patch(`/api/videos/${encodeURIComponent(video.id)}`, {
        data: { title: "E2E Sample Clip Edited", description: "Updated" },
      });
      expect(patch.ok()).toBe(true);
      await page.reload();
      await expect(page.getByText("E2E Sample Clip Edited")).toBeVisible();
      await page.waitForLoadState("networkidle");

      // Clean up uploaded video
      expect((await page.request.delete(`/api/videos/${encodeURIComponent(video.id)}`)).ok()).toBe(
        true,
      );
    }

    // 3. Playlists CRUD persists in real SQLite
    const createPl = await page.request.post("/api/music/playlists", {
      data: { name: "E2E Playlist" },
    });
    expect(createPl.ok()).toBe(true);

    const playlist = (await createPl.json()) as { id: number; name: string };
    const listPl = (await (await page.request.get("/api/music/playlists")).json()) as Array<{
      id: number;
      name: string;
    }>;
    expect(listPl.some((p) => p.id === playlist.id && p.name === "E2E Playlist")).toBe(true);
    expect((await page.request.delete(`/api/music/playlists/${playlist.id}`)).ok()).toBe(true);

    // 4. Invalid magnet link rejected cleanly by real backend
    const badMagnet = await page.request.post("/api/videos/torrent/resolve", {
      data: { magnet: "not-a-magnet-link" },
    });
    expect(badMagnet.status()).toBe(400);
  });

  test("verifies queue/history canonical vs legacy parity, deprecation headers, and pagination", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/queue", status: 400 });
    guard.expectHttpError({ url: "/api/history", status: 400 });

    await loginAsAdmin(page);

    // Canonical /api/queue and /api/history have no Deprecation header
    const qCanon = await page.request.get("/api/queue?page=1&limit=20&target=teamspeak&kind=video");
    expect(qCanon.status()).toBe(200);
    expect(qCanon.headers().deprecation).toBeUndefined();

    const hCanon = await page.request.get("/api/history?page=1&limit=10&target=discord");
    expect(hCanon.status()).toBe(200);
    expect(hCanon.headers().deprecation).toBeUndefined();

    // Legacy aliases remain compatible and emit RFC 8594 Deprecation + Link headers
    const qLegacy = await page.request.get("/api/videos/queue?page=1&limit=20&target=teamspeak");
    expect(qLegacy.status()).toBe(200);
    expect(qLegacy.headers().deprecation).toBe("true");
    expect(qLegacy.headers().link).toContain("/api/queue");

    const hLegacy = await page.request.get("/api/videos/history?page=1&limit=10");
    expect(hLegacy.status()).toBe(200);
    expect(hLegacy.headers().deprecation).toBe("true");
    expect(hLegacy.headers().link).toContain("/api/history?kind=video");

    // Invalid pagination & invalid kind rejected with 400
    expect((await page.request.get("/api/queue?kind=invalid")).status()).toBe(400);
    expect((await page.request.get("/api/history?page=0")).status()).toBe(400);

    // UI renders /history cleanly
    await page.goto("/history");
    await expect(page.getByRole("heading", { name: /Histórico/i }).first()).toBeVisible();
  });
});
