import { expect, test } from "./fixtures/runtime-guard";

test.describe("Torrent form & video upload modal", () => {
  test("preserves drafts, keyboard navigation, metric isolation, and multi-file selection (11 checks)", async ({
    page,
  }) => {
    let resolves = 0;
    let torrentEnabled = false;
    let submitted: Record<string, unknown> | undefined;

    await page.route("**/api/**", async (route) => {
      const url = new URL(route.request().url());
      const path = url.pathname;

      if (path === "/api/settings") {
        await route.fulfill({ json: { torrentEnabled } });

        return;
      }

      if (path === "/api/videos/torrent/resolve") {
        resolves++;

        const files =
          resolves === 1
            ? [{ index: 3, path: "movie.mp4", name: "movie.mp4", sizeBytes: 100 }]
            : [
                { index: 3, path: "movie.mp4", name: "movie.mp4", sizeBytes: 100 },
                { index: 9, path: "other.mkv", name: "other.mkv", sizeBytes: 200 },
              ];
        await route.fulfill({
          json: {
            resolutionId: `00000000-0000-4000-8000-${String(resolves).padStart(12, "0")}`,
            name: "Authorized",
            infoHash: "a".repeat(40),
            totalBytes: 300,
            peers: 2,
            files: {
              data: files,
              meta: {
                page: 1,
                limit: 20,
                total: files.length,
                totalPages: 1,
                hasNextPage: false,
                hasPreviousPage: false,
              },
            },
          },
        });

        return;
      }

      if (path === "/api/videos/queue") {
        submitted = route.request().postDataJSON() as Record<string, unknown>;
        await route.fulfill({ json: { id: "queued" } });

        return;
      }

      if (path === "/api/videos/player") {
        await route.fulfill({
          json: {
            state: "playing",
            currentVideo: { id: "active", provider: "torrent" },
            position: 0,
            volume: 20,
          },
        });

        return;
      }

      await route.abort();
    });

    await page.goto("/tests/e2e/harness.html?fixture=torrent-form");

    // 1. Magnet Link hidden while torrentEnabled is false
    await expect(page.getByRole("tab", { name: "Magnet Link" })).toHaveCount(0);

    // 2. Magnet Link appears as a tab when torrentEnabled becomes true
    torrentEnabled = true;
    await page.evaluate(() => window.__e2e?.invalidateSettings?.());

    const magnetTab = page.locator("#video-torrent-tab");
    await expect(magnetTab).toHaveAttribute("role", "tab");

    // Preserve upload draft before switching tabs
    await page.locator("#upload-title").fill("Upload mantido");

    // 3. ArrowRight activates next tab
    await page.locator("#video-upload-tab").focus();
    await page.keyboard.press("ArrowRight");
    await expect(magnetTab).toHaveAttribute("aria-selected", "true");

    await page
      .locator("#torrent-magnet")
      .fill(
        "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent",
      );
    await page.locator("#torrent-title").fill("Meu título");
    await page.locator("#torrent-description").fill("Rascunho preservado");

    // 4. Single video selected automatically
    await page.getByRole("button", { name: "Buscar informações" }).click();
    await expect(page.locator("#torrent-file")).toHaveValue("3");

    // 5 & 6. 500 torrent metric bursts cause 0 unrelated form renders and preserve focus + selection
    const metricsIsolation = await page.evaluate(async () => {
      const title = document.getElementById("torrent-title") as HTMLInputElement;
      title.focus();
      title.setSelectionRange(2, 5);
      await new Promise((resolve) => setTimeout(resolve, 60));

      const before = window.__e2e!.getFormRenders!();
      window.__e2e!.emitTorrentMetrics!(500);
      await new Promise((resolve) => setTimeout(resolve, 60));

      const after = window.__e2e!.getFormRenders!();

      return {
        unrelatedRenders: after - before,
        focused: document.activeElement === title,
        selectionStart: title.selectionStart,
        selectionEnd: title.selectionEnd,
      };
    });
    expect(metricsIsolation.unrelatedRenders).toBe(0);
    expect(metricsIsolation.focused).toBe(true);
    expect(metricsIsolation.selectionStart).toBe(2);
    expect(metricsIsolation.selectionEnd).toBe(5);

    // 7. Background data update preserves draft and DOM element identity
    const preservedIdentity = await page.evaluate(async () => {
      const title = document.getElementById("torrent-title") as HTMLInputElement;
      window.__e2e!.refetchTorrentFiles!();
      await new Promise((resolve) => setTimeout(resolve, 60));

      return {
        sameNode: document.getElementById("torrent-title") === title,
        value: title.value,
      };
    });
    expect(preservedIdentity.sameNode).toBe(true);
    expect(preservedIdentity.value).toBe("Meu título");

    // 8. Multiple videos require explicit selection
    await page.getByRole("button", { name: "Buscar informações" }).click();
    await expect(page.locator("#torrent-file")).toHaveValue("");

    // 9 & 10. Selecting file 9 and submitting enqueues provider + fileIndex + preserved title/description
    await page.locator("#torrent-file").selectOption("9");
    await page.getByRole("button", { name: "Adicionar à fila" }).click();

    await expect.poll(() => submitted).toBeDefined();
    await expect.poll(() => page.evaluate(() => window.__e2e!.getQueuedCount!())).toBe(1);
    expect(submitted?.provider).toBe("torrent");
    expect(submitted?.fileIndex).toBe(9);
    expect(submitted?.title).toBe("Meu título");
    expect(submitted?.description).toBe("Rascunho preservado");

    // 11. Torrent actions preserve upload draft
    await page.getByRole("tab", { name: "Enviar arquivo" }).click();
    await expect(page.locator("#upload-title")).toHaveValue("Upload mantido");
  });
});
