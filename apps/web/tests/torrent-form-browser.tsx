import type { PaginatedResponse, TorrentFileItem } from "@soundbot/shared";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Profiler, StrictMode } from "react";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";

import { TorrentStats } from "../src/components/video/TorrentStats";
import { VideoUploadModal } from "../src/components/video/VideoUploadModal";
import { applyPlaybackMessage } from "../src/lib/playback-events";

const delay = () => new Promise((resolve) => setTimeout(resolve, 60));
function check(value: unknown, message: string): asserts value {
  if (!value) throw new Error(message);
}

function input(id: string, value: string) {
  const element = document.getElementById(id) as
    HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;
  const prototype =
    element.tagName === "TEXTAREA"
      ? HTMLTextAreaElement.prototype
      : element.tagName === "SELECT"
        ? HTMLSelectElement.prototype
        : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(prototype, "value")!.set!.call(element, value);
  element.dispatchEvent(
    new Event(element.tagName === "SELECT" ? "change" : "input", { bubbles: true }),
  );
}

async function run() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  client.setQueryData(["/videos/player"], { currentVideo: { id: "active", provider: "torrent" } });

  let resolves = 0;
  let queued = 0;
  let formRenders = 0;
  let submitted: Record<string, unknown> | undefined;
  let torrentEnabled = false;
  const originalFetch = window.fetch;
  window.fetch = async (url, options) => {
    const path = String(url);
    let result: unknown;
    if (path === "/api/settings") result = { torrentEnabled };
    else if (path === "/api/videos/torrent/resolve") {
      resolves++;

      const files =
        resolves === 1
          ? [{ index: 3, path: "movie.mp4", name: "movie.mp4", sizeBytes: 100 }]
          : [
              { index: 3, path: "movie.mp4", name: "movie.mp4", sizeBytes: 100 },
              { index: 9, path: "other.mkv", name: "other.mkv", sizeBytes: 200 },
            ];
      result = {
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
      };
    } else if (path === "/api/videos/queue") {
      submitted = JSON.parse(String(options?.body)) as Record<string, unknown>;
      result = { id: "queued" };
    } else if (path === "/api/videos/player")
      result = {
        state: "playing",
        currentVideo: { id: "active", provider: "torrent" },
        position: 0,
        volume: 20,
      };
    else throw new Error(`Unexpected request: ${path}`);

    return new Response(JSON.stringify(result), {
      headers: { "content-type": "application/json" },
    });
  };

  const root = createRoot(document.getElementById("root")!);
  try {
    flushSync(() =>
      root.render(
        <StrictMode>
          <QueryClientProvider client={client}>
            <Profiler id="torrent-form" onRender={() => formRenders++}>
              <VideoUploadModal onClose={() => queued++} />
            </Profiler>
            <TorrentStats videoId="active" />
          </QueryClientProvider>
        </StrictMode>,
      ),
    );
    await delay();
    check(
      ![...document.querySelectorAll("button")].some(
        (button) => button.textContent === "Magnet Link",
      ),
      "Magnet Link must be hidden while torrentEnabled is false",
    );
    torrentEnabled = true;
    await client.invalidateQueries({ queryKey: ["/settings"] });
    await delay();

    const magnetTab = document.getElementById("video-torrent-tab")!;
    check(
      magnetTab.getAttribute("role") === "tab",
      "Magnet Link must appear as a tab when torrentEnabled is true",
    );
    input("upload-title", "Upload mantido");

    const fileTab = document.getElementById("video-upload-tab")!;
    fileTab.focus();
    fileTab.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await delay();
    check(
      magnetTab.getAttribute("aria-selected") === "true",
      "ArrowRight must activate the next tab",
    );
    input(
      "torrent-magnet",
      "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F&xs=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2Fbig-buck-bunny.torrent",
    );
    input("torrent-title", "Meu título");
    input("torrent-description", "Rascunho preservado");
    await delay();

    const find = () =>
      [...document.querySelectorAll("button")].find(
        (button) => button.textContent === "Buscar informações",
      )!;
    find().click();
    await delay();
    await delay();
    check(
      (document.getElementById("torrent-file") as HTMLSelectElement)?.value === "3",
      "A single video must be selected automatically",
    );

    const title = document.getElementById("torrent-title") as HTMLInputElement;
    title.focus();
    title.setSelectionRange(2, 5);

    const before = formRenders;

    for (let index = 0; index < 500; index++)
      applyPlaybackMessage(
        client,
        JSON.stringify({
          type: "video:torrent",
          payload: {
            videoId: "active",
            peers: 2,
            downloadBytesPerSecond: 100,
            receivedBytes: index,
            bufferBytes: 1024,
            bufferSeconds: null,
            temporaryBytes: 64,
            cacheBytes: 1024,
            swarm: "connected",
          },
        }),
      );
    await delay();
    check(formRenders === before, "Torrent metrics must not render the form");
    check(
      document.activeElement === title && title.selectionStart === 2 && title.selectionEnd === 5,
      "Metrics must preserve focus and selection",
    );

    const isolatedRenders = formRenders - before;
    const key = client.getQueryCache().findAll({ queryKey: ["/videos/torrent/files"] })[0]!
      .queryKey;
    client.setQueryData<PaginatedResponse<TorrentFileItem>>(key, (old) =>
      old ? { ...old, data: old.data.map((file) => ({ ...file, name: "Refetched" })) } : old,
    );
    await delay();
    check(
      title === document.getElementById("torrent-title") && title.value === "Meu título",
      "Background data must preserve draft and element identity",
    );
    find().click();
    await delay();
    await delay();
    check(
      (document.getElementById("torrent-file") as HTMLSelectElement).value === "",
      "Multiple videos require explicit selection",
    );
    input("torrent-file", "9");
    await delay();
    [...document.querySelectorAll("button")]
      .find((button) => button.textContent === "Adicionar à fila")!
      .click();
    await delay();
    await delay();
    check(
      queued === 1 && submitted?.provider === "torrent" && submitted.fileIndex === 9,
      "Form must enqueue the selected provider and file",
    );
    check(
      submitted.title === "Meu título" && submitted.description === "Rascunho preservado",
      "Metadata changes must preserve title and description",
    );

    [...document.querySelectorAll("button")]
      .find((button) => button.textContent === "Enviar arquivo")!
      .click();
    await delay();
    check(
      (document.getElementById("upload-title") as HTMLInputElement).value === "Upload mantido",
      "Torrent actions must preserve upload draft",
    );

    return { checks: 11, metricEvents: 500, unrelatedFormRenders: isolatedRenders, queued };
  } finally {
    flushSync(() => root.unmount());
    client.clear();
    window.fetch = originalFetch;
  }
}

declare global {
  interface Window {
    runTorrentFormChecks: () => Promise<Awaited<ReturnType<typeof run>>>;
  }
}
window.runTorrentFormChecks = run;
