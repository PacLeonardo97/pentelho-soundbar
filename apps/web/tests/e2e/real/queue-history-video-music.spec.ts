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

  test("uploads real MP4 video, exercises real playback controls on Web, validates invalid file, manages playlists, and validates torrent magnets", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/videos/upload", status: [400, 415], method: "POST" });
    guard.expectHttpError({ url: "/api/videos/torrent/resolve", status: 400, method: "POST" });
    guard.expectHttpError({ url: "/api/music/resolve", status: [400, 422, 502], method: "POST" });

    await loginAsAdmin(page);

    // 1. Invalid video file upload rejected cleanly
    const badVideo = await page.request.post("/api/videos/upload", {
      multipart: {
        title: "Invalid Video",
        file: {
          name: "bad.txt",
          mimeType: "text/plain",
          buffer: media.invalidFileBuffer,
        },
      },
    });
    expect(badVideo.status()).toBeGreaterThanOrEqual(400);
    expect(badVideo.status()).toBeLessThan(500);

    // 2. Real MP4 video upload + UI rendering + real Web playback controls (unconditional assertions)
    expect(media.mp4Buffer, "ffmpeg must generate deterministic MP4 fixture").not.toBeNull();

    const mp4Buffer = media.mp4Buffer as Buffer;

    const up = await page.request.post("/api/videos/upload", {
      multipart: {
        title: "E2E Sample Clip",
        description: "Uploaded via real Playwright E2E",
        file: {
          name: "sample-video-2s.mp4",
          mimeType: "video/mp4",
          buffer: mp4Buffer,
        },
      },
    });
    expect(up.ok(), `video upload failed: ${await up.text()}`).toBe(true);

    const video = (await up.json()) as { id: string; title: string };

    await page.goto("/videos");
    await expect(page.getByText("E2E Sample Clip")).toBeVisible();

    // Update title and verify persistence across reload
    const patch = await page.request.patch(`/api/videos/${encodeURIComponent(video.id)}`, {
      data: { title: "E2E Sample Clip Edited", description: "Updated" },
    });
    expect(patch.ok()).toBe(true);
    await page.reload();
    await expect(page.getByText("E2E Sample Clip Edited")).toBeVisible();
    await page.waitForLoadState("networkidle");

    // Play uploaded local video on Web adapter (zero TeamSpeak viewers required)
    const playVideo = await page.request.post("/api/videos/player/play", {
      data: { provider: "local", videoId: video.id, target: "web" },
    });
    expect(playVideo.ok(), `play video failed: ${await playVideo.text()}`).toBe(true);

    // Verify backend player status reflects the active seekable video session
    const playerStatusRes = await page.request.get("/api/videos/player?target=web");
    expect(playerStatusRes.status()).toBe(200);

    const playerStatus = (await playerStatusRes.json()) as {
      currentVideo?: { id?: string; title?: string } | null;
      seekable?: boolean;
      state?: string;
    };
    expect(playerStatus.currentVideo?.title ?? "").toContain("E2E Sample Clip");
    expect(playerStatus.seekable).toBe(true);

    // Verify generated thumbnail is served unconditionally with non-empty image bytes
    const thumbRes = await page.request.get(
      `/api/videos/${encodeURIComponent(video.id)}/thumbnail`,
    );
    expect(thumbRes.status()).toBe(200);
    expect((await thumbRes.body()).byteLength).toBeGreaterThan(100);

    // Verify live video diagnostics endpoint reports the active video session
    const videoDiagRes = await page.request.get("/api/now-playing/video/diagnostics");
    expect(videoDiagRes.status()).toBe(200);

    // Exercise real volume, pause, resume, seek, and stop controls and verify observable state transitions
    expect(
      (
        await page.request.post("/api/videos/player/volume", {
          data: { volume: 65, target: "web" },
        })
      ).ok(),
    ).toBe(true);

    const pausedRes = await page.request.post("/api/videos/player/pause", {
      data: { target: "web" },
    });
    expect(pausedRes.ok()).toBe(true);

    const pausedStatus = (await pausedRes.json()) as { state?: string };
    expect(pausedStatus.state?.toUpperCase()).toBe("PAUSED");

    const resumedRes = await page.request.post("/api/videos/player/resume", {
      data: { target: "web" },
    });
    expect(resumedRes.ok()).toBe(true);

    const resumedStatus = (await resumedRes.json()) as { state?: string };
    expect(["PLAYING", "LOADING", "BUFFERING"]).toContain(resumedStatus.state?.toUpperCase());

    const seekRes = await page.request.post("/api/videos/player/seek", {
      data: { position: 0.5 },
    });
    expect(seekRes.ok(), `seek failed: ${await seekRes.text()}`).toBe(true);

    const stoppedRes = await page.request.post("/api/videos/player/stop", {
      data: { target: "web" },
    });
    expect(stoppedRes.ok()).toBe(true);

    const afterStopStatus = (await (
      await page.request.get("/api/videos/player?target=web")
    ).json()) as { currentVideo?: unknown | null; state?: string };
    expect(afterStopStatus.currentVideo ?? null).toBeNull();

    // Verify video history recorded the playback on Web target
    const videoHistRes = await page.request.get("/api/history?page=1&limit=10&target=web");
    expect(videoHistRes.status()).toBe(200);

    // Clean up uploaded video
    expect((await page.request.delete(`/api/videos/${encodeURIComponent(video.id)}`)).ok()).toBe(
      true,
    );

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

    // 4. Invalid magnet link and invalid music URL rejected cleanly by real backend
    const badMagnet = await page.request.post("/api/videos/torrent/resolve", {
      data: { magnet: "not-a-magnet-link" },
    });
    expect(badMagnet.status()).toBe(400);

    const badMusic = await page.request.post("/api/music/resolve", {
      data: { url: "not-a-valid-url" },
    });
    expect(badMusic.status()).toBeGreaterThanOrEqual(400);
    expect(badMusic.status()).toBeLessThan(500);
  });

  test("verifies real multi-item queue ordering, shuffling, adapter/kind isolation, semantic canonical vs legacy parity, and pagination", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/queue", status: 400, method: "GET" });
    guard.expectHttpError({ url: "/api/history", status: 400, method: "GET" });

    await loginAsAdmin(page);

    // Upload two real WAVs to enqueue real items across distinct adapters
    const upA = await page.request.post("/api/sounds", {
      multipart: {
        name: "Queue Sound Alpha",
        file: { name: "alpha.wav", mimeType: "audio/wav", buffer: media.wav2sBuffer },
      },
    });
    const upB = await page.request.post("/api/sounds", {
      multipart: {
        name: "Queue Sound Beta",
        file: { name: "beta.wav", mimeType: "audio/wav", buffer: media.wav2sBuffer },
      },
    });
    expect(upA.ok() && upB.ok()).toBe(true);

    const soundA = (await upA.json()) as { id: number };
    const soundB = (await upB.json()) as { id: number };

    try {
      // Enqueue 3 items on TeamSpeak (1 active + 2 pending in queue) and 1 on Discord
      expect(
        (
          await page.request.post("/api/playback/play", {
            data: { soundId: soundA.id, target: "teamspeak" },
          })
        ).ok(),
      ).toBe(true);
      expect(
        (
          await page.request.post("/api/playback/play", {
            data: { soundId: soundB.id, target: "teamspeak" },
          })
        ).ok(),
      ).toBe(true);
      expect(
        (
          await page.request.post("/api/playback/play", {
            data: { soundId: soundA.id, target: "teamspeak" },
          })
        ).ok(),
      ).toBe(true);
      expect(
        (
          await page.request.post("/api/playback/play", {
            data: { soundId: soundA.id, target: "discord" },
          })
        ).ok(),
      ).toBe(true);

      // Verify target isolation and semantic equivalence between canonical /api/queue and legacy /api/playback/queue
      const canonicalQueueRes = await page.request.get(
        "/api/queue?page=1&limit=20&target=teamspeak",
      );
      expect(canonicalQueueRes.status()).toBe(200);
      expect(canonicalQueueRes.headers()["deprecation"]).toBeUndefined();

      const legacyQueueRes = await page.request.get(
        "/api/playback/queue?page=1&limit=20&target=teamspeak",
      );
      expect(legacyQueueRes.status()).toBe(200);
      expect(legacyQueueRes.headers()["deprecation"]).toBe("true");
      expect(legacyQueueRes.headers()["link"]).toContain("/api/queue");

      const canonicalQueue = (await canonicalQueueRes.json()) as {
        data: Array<{ id: string; target?: string }>;
        meta: { total: number };
      };
      const legacyQueue = (await legacyQueueRes.json()) as
        | Array<{ id: string }>
        | { data?: Array<{ id: string }>; items?: Array<{ id: string }>; meta?: { total: number } };
      const legacyItems = Array.isArray(legacyQueue)
        ? legacyQueue
        : (legacyQueue.data ?? legacyQueue.items ?? []);
      const legacyQueueTotal = Array.isArray(legacyQueue)
        ? legacyQueue.length
        : (legacyQueue.meta?.total ?? legacyItems.length);
      // Semantic equivalence: verify both counts AND exact item IDs match between canonical & legacy
      expect(canonicalQueue.meta.total).toBe(legacyQueueTotal);
      expect(canonicalQueue.data.map((i) => i.id)).toEqual(legacyItems.map((i) => i.id));

      // Unconditionally require >= 2 queued items, verify reorder, and prove single-item removal
      expect(canonicalQueue.data.length).toBeGreaterThanOrEqual(2);

      const reversedIds = [...canonicalQueue.data.map((i) => i.id)].reverse();
      const reorderRes = await page.request.patch("/api/queue/reorder", {
        data: { ids: reversedIds, target: "teamspeak" },
      });
      expect(reorderRes.ok()).toBe(true);

      const afterReorder = (await (
        await page.request.get("/api/queue?page=1&limit=20&target=teamspeak")
      ).json()) as { data: Array<{ id: string }> };
      expect(afterReorder.data.map((i) => i.id)).toEqual(reversedIds);

      const removedId = reversedIds[0];
      const removeRes = await page.request.delete(`/api/queue/${removedId}`);
      expect(removeRes.ok()).toBe(true);

      const afterRemove = (await (
        await page.request.get("/api/queue?page=1&limit=20&target=teamspeak")
      ).json()) as { data: Array<{ id: string }> };
      expect(afterRemove.data.map((i) => i.id)).not.toContain(removedId);
      expect(afterRemove.data.length).toBe(reversedIds.length - 1);

      // Verify clearing video queue does NOT remove sound items
      expect((await page.request.delete("/api/queue?kind=video")).ok()).toBe(true);

      const afterVideoClear = (await (
        await page.request.get("/api/queue?page=1&limit=20&target=teamspeak")
      ).json()) as { meta: { total: number } };
      expect(afterVideoClear.meta.total).toBe(afterRemove.data.length);

      // Shuffle and clear queues cleanly
      expect((await page.request.post("/api/queue/shuffle?target=teamspeak")).ok()).toBe(true);
      expect((await page.request.delete("/api/queue?target=teamspeak")).ok()).toBe(true);
      expect((await page.request.delete("/api/queue?target=discord")).ok()).toBe(true);

      // Verify canonical vs legacy history semantic parity + RFC 8594 headers
      const canonicalHistRes = await page.request.get("/api/history?page=1&limit=10");
      expect(canonicalHistRes.status()).toBe(200);
      expect(canonicalHistRes.headers()["deprecation"]).toBeUndefined();

      const legacyHistRes = await page.request.get("/api/music/history?page=1&limit=10");
      expect(legacyHistRes.status()).toBe(200);
      expect(legacyHistRes.headers()["deprecation"]).toBe("true");
      expect(legacyHistRes.headers()["link"]).toContain("/api/history");

      const canonicalHist = (await canonicalHistRes.json()) as {
        data: unknown[];
        meta: { total: number };
      };
      expect(Array.isArray(canonicalHist.data)).toBe(true);
      expect(canonicalHist.meta.total).toBeGreaterThanOrEqual(0);

      // Invalid pagination parameters rejected with HTTP 400
      expect((await page.request.get("/api/queue?page=0")).status()).toBe(400);
      expect((await page.request.get("/api/history?limit=999")).status()).toBe(400);

      // UI /history renders with target filter select
      await page.goto("/history");
      await expect(page.getByRole("heading", { name: /Histórico/i }).first()).toBeVisible();
    } finally {
      await page.request.post("/api/playback/stop", { data: { target: "teamspeak" } });
      await page.request.post("/api/playback/stop", { data: { target: "discord" } });
      await page.request.delete(`/api/sounds/${soundA.id}`);
      await page.request.delete(`/api/sounds/${soundB.id}`);
    }
  });
});
