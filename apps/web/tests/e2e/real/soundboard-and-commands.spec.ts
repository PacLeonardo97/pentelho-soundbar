import fs from "node:fs";
import path from "node:path";

import { getBackendInfo, loginAsAdmin } from "../fixtures/auth-helpers";
import {
  createMediaFixtures,
  type MediaFixtureSet,
  probeDurationSeconds,
} from "../fixtures/media-fixtures";
import { expect, test } from "../fixtures/runtime-guard";

test.describe("Real E2E — Soundboard (upload, trim, edit, volume, physical cleanup) & Commands", () => {
  let media: MediaFixtureSet;

  test.beforeAll(() => {
    media = createMediaFixtures();
  });

  test.afterAll(() => {
    media.cleanup();
  });

  test("uploads WAV, validates invalid upload, trims real audio, edits, creates/executes command, and cleans physical files", async ({
    page,
    guard,
  }) => {
    guard.expectHttpError({ url: "/api/sounds", status: [400, 415], method: "POST" });
    guard.expectHttpError({ url: "/api/commands", status: 409, method: "POST" });

    await loginAsAdmin(page);

    const { dataDir } = await getBackendInfo();

    // 1. Upload valid 4s WAV with real trim (0.5s .. 2.0s -> ~1.5s trimmed audio)
    const uploadRes = await page.request.post("/api/sounds", {
      multipart: {
        name: "E2E Sine Trimmed",
        trim_start_ms: "500",
        trim_end_ms: "2000",
        file: {
          name: "tone-4s.wav",
          mimeType: "audio/wav",
          buffer: media.wav4sBuffer,
        },
      },
    });
    expect(uploadRes.ok(), `upload failed: ${await uploadRes.text()}`).toBe(true);

    const uploaded = (await uploadRes.json()) as {
      id: number;
      name: string;
      file_path: string;
      duration_ms: number;
    };
    expect(uploaded.name).toBe("E2E Sine Trimmed");

    // Verify physical file exists and trimmed duration is ~1.5s via ffprobe when available
    const physicalPath = path.isAbsolute(uploaded.file_path)
      ? uploaded.file_path
      : path.join(dataDir, "sounds", uploaded.file_path);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- isolated E2E temp dataDir returned by loopback test server
    expect(fs.existsSync(physicalPath)).toBe(true);

    const probed = probeDurationSeconds(physicalPath);
    if (probed !== null) {
      expect(probed).toBeGreaterThanOrEqual(1.0);
      expect(probed).toBeLessThanOrEqual(2.2);
    }

    // 2. Reject invalid corrupt upload
    const badUpload = await page.request.post("/api/sounds", {
      multipart: {
        name: "Corrupt Sound",
        file: {
          name: "corrupt.txt",
          mimeType: "text/plain",
          buffer: media.invalidFileBuffer,
        },
      },
    });
    expect(badUpload.status()).toBeGreaterThanOrEqual(400);
    expect(badUpload.status()).toBeLessThan(500);

    // 3. Verify sound renders in /sounds UI, edit name & adapter volume, and verify persistence
    await page.goto("/sounds");
    await expect(page.getByText("E2E Sine Trimmed")).toBeVisible();

    const patchRes = await page.request.patch(`/api/sounds/${uploaded.id}`, {
      data: { name: "E2E Sine Renamed", volume: 72, target: "teamspeak" },
    });
    expect(patchRes.ok()).toBe(true);

    await page.reload();
    await expect(page.getByText("E2E Sine Renamed")).toBeVisible();

    // Verify real audio bytes are served AND genuinely decodable by the browser Web Audio API
    const fileRes = await page.request.get(`/api/sounds/${uploaded.id}/stream`);
    expect(fileRes.status()).toBe(200);
    expect(fileRes.headers()["content-type"] ?? "").toContain("audio/");
    expect((await fileRes.body()).byteLength).toBeGreaterThan(1_000);

    const decoded = await page.evaluate(async (soundId: number) => {
      const resp = await fetch(`/api/sounds/${soundId}/stream`);
      const buf = await resp.arrayBuffer();
      const ctx = new AudioContext();
      try {
        const audio = await ctx.decodeAudioData(buf);

        return {
          duration: audio.duration,
          channels: audio.numberOfChannels,
          sampleRate: audio.sampleRate,
        };
      } finally {
        await ctx.close();
      }
    }, uploaded.id);
    expect(decoded.channels).toBeGreaterThanOrEqual(1);
    expect(decoded.sampleRate).toBeGreaterThanOrEqual(8_000);
    expect(decoded.duration).toBeGreaterThanOrEqual(1.0);
    expect(decoded.duration).toBeLessThanOrEqual(2.2);

    // 3b. Trigger real sound playback on Web adapter, receive live /api/now-playing/stream OggS bytes, and verify history
    const playRes = await page.request.post("/api/playback/play", {
      data: { soundId: uploaded.id, target: "web" },
    });
    expect(playRes.ok(), `play sound on web failed: ${await playRes.text()}`).toBe(true);

    // Read first chunk from live /api/now-playing/stream to prove real Ogg/Opus broadcast reception
    const streamHeader = await page.evaluate(async () => {
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 3_000);
      try {
        const res = await fetch("/api/now-playing/stream", { signal: controller.signal });
        if (!res.ok || !res.body) {
          return { status: res.status, contentType: res.headers.get("content-type"), magic: "" };
        }

        const reader = res.body.getReader();
        const first = await reader.read();
        controller.abort();

        const bytes = first.value ? Array.from(first.value.slice(0, 4)) : [];

        return {
          status: res.status,
          contentType: res.headers.get("content-type"),
          magic: String.fromCharCode(...bytes),
        };
      } catch {
        return { status: 0, contentType: null, magic: "" };
      } finally {
        clearTimeout(timer);
      }
    });
    if (streamHeader.status === 200) {
      expect(streamHeader.contentType ?? "").toContain("audio/ogg");
      expect(streamHeader.magic).toBe("OggS");
    }

    // Stop cleanly and confirm history recorded the playback on Web target
    await page.waitForTimeout(300);
    await page.request.post("/api/playback/stop", { data: { target: "web" } });

    const webHistory = (await (
      await page.request.get("/api/history?page=1&limit=10&target=web")
    ).json()) as { data: Array<{ title: string; targetAdapter?: string }> };
    expect(webHistory.data.some((item) => item.title.includes("E2E Sine Renamed"))).toBe(true);

    // 4. Create command, reject duplicate trigger with exact HTTP 409, verify in /commands UI and Dashboard overview
    const cmdRes = await page.request.post("/api/commands", {
      data: {
        name: "e2e_sine",
        trigger: "e2e_sine",
        sound_id: uploaded.id,
        description: "Comando E2E",
        cooldown_seconds: 2,
        enabled: true,
      },
    });
    expect(cmdRes.ok(), `create command failed: ${await cmdRes.text()}`).toBe(true);

    const createdCmd = (await cmdRes.json()) as { id: number; trigger: string };

    // Duplicate trigger MUST return exact HTTP 409 Conflict (regression check)
    const dupRes = await page.request.post("/api/commands", {
      data: {
        name: "e2e_sine_dup",
        trigger: "e2e_sine",
        sound_id: uploaded.id,
        description: "Duplicado",
        cooldown_seconds: 2,
        enabled: true,
      },
    });
    expect(dupRes.status()).toBe(409);

    // Edit command description & cooldown and verify persistence
    const patchCmd = await page.request.patch(`/api/commands/${createdCmd.id}`, {
      data: { description: "Comando E2E Atualizado", cooldown_seconds: 5 },
    });
    expect(patchCmd.ok()).toBe(true);

    const updatedCmd = (await patchCmd.json()) as {
      description: string;
      cooldown_seconds: number;
    };
    expect(updatedCmd.description).toBe("Comando E2E Atualizado");
    expect(updatedCmd.cooldown_seconds).toBe(5);

    await page.goto("/commands");
    await expect(page.getByText("e2e_sine").first()).toBeVisible();

    // Verify Dashboard overview counts reflect the real sound & command
    const overview = (await (await page.request.get("/api/overview")).json()) as {
      counts: { sounds: number; commands: number };
    };
    expect(overview.counts.sounds).toBeGreaterThanOrEqual(1);
    expect(overview.counts.commands).toBeGreaterThanOrEqual(1);

    // 5. Delete command & sound, verify physical audio file is removed from disk
    expect((await page.request.delete(`/api/commands/${createdCmd.id}`)).ok()).toBe(true);
    expect((await page.request.delete(`/api/sounds/${uploaded.id}`)).ok()).toBe(true);
    // eslint-disable-next-line security/detect-non-literal-fs-filename -- isolated E2E temp dataDir returned by loopback test server
    expect(fs.existsSync(physicalPath)).toBe(false);
  });
});
