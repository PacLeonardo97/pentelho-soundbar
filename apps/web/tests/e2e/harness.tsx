import type { PaginatedResponse, TorrentFileItem } from "@soundbot/shared";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Profiler, StrictMode, useState } from "react";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";

import { Modal } from "../../src/components/Modal";
import { TorrentStats } from "../../src/components/video/TorrentStats";
import { VideoUploadModal } from "../../src/components/video/VideoUploadModal";
import { RemoteProviderForm } from "../../src/components/voiceTriggers/RemoteProviderForm";
import { VoiceEngineTestLab } from "../../src/components/voiceTriggers/VoiceEnginePanel";
import { VoiceModelsSection } from "../../src/components/voiceTriggers/VoiceModelsSection";
import { VoiceSettings } from "../../src/components/voiceTriggers/VoiceSettings";
import { applyPlaybackMessage } from "../../src/lib/playback-events";
import { Sounds } from "../../src/pages/sounds";
import type { VoiceEngineProviderHealth, VoiceProviderConfig } from "../../src/types/voiceTriggers";

interface ModalConfig {
  open: boolean;
  clickOutside: boolean;
  closeDisabled: boolean;
}

interface E2EBridge {
  getFormRenders?: () => number;
  getQueuedCount?: () => number;
  invalidateSettings?: () => Promise<void>;
  emitTorrentMetrics?: (count: number) => void;
  refetchTorrentFiles?: () => void;
  setModalConfig?: (patch: Partial<ModalConfig>) => void;
  getModalCloses?: () => number;
  updateProviderInitial?: (patch: Partial<VoiceProviderConfig>) => void;
  wasProviderClosed?: () => boolean;
  invalidateModels?: () => Promise<void>;
  unmountAndCheckObjectUrls?: () => { created: number; leaked: number };
}

declare global {
  interface Window {
    __e2e?: E2EBridge;
  }
}

const rootElement = document.getElementById("root")!;
const root: Root = createRoot(rootElement);
const fixture = new URLSearchParams(window.location.search).get("fixture");

if (fixture === "sounds") {
  root.render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <Sounds />
      </MemoryRouter>
    </QueryClientProvider>,
  );
} else if (fixture === "torrent-form") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  client.setQueryData(["/videos/player"], { currentVideo: { id: "active", provider: "torrent" } });

  let formRenders = 0;
  let queued = 0;

  window.__e2e = {
    getFormRenders: () => formRenders,
    getQueuedCount: () => queued,
    invalidateSettings: () => client.invalidateQueries({ queryKey: ["/settings"] }),
    emitTorrentMetrics: (count: number) => {
      for (let index = 0; index < count; index++) {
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
      }
    },
    refetchTorrentFiles: () => {
      const key = client.getQueryCache().findAll({ queryKey: ["/videos/torrent/files"] })[0]!
        .queryKey;
      client.setQueryData<PaginatedResponse<TorrentFileItem>>(key, (old) =>
        old ? { ...old, data: old.data.map((file) => ({ ...file, name: "Refetched" })) } : old,
      );
    },
  };

  root.render(
    <StrictMode>
      <QueryClientProvider client={client}>
        <Profiler
          id="torrent-form"
          onRender={() => {
            formRenders++;
          }}
        >
          <VideoUploadModal
            defaultTarget="teamspeak"
            onClose={() => {
              queued++;
            }}
          />
        </Profiler>
        <TorrentStats videoId="active" />
      </QueryClientProvider>
    </StrictMode>,
  );
} else if (fixture === "modal") {
  let closes = 0;
  let updateConfig: ((patch: Partial<ModalConfig>) => void) | undefined;

  function ModalHarness() {
    const [config, setConfig] = useState<ModalConfig>({
      open: false,
      clickOutside: true,
      closeDisabled: false,
    });

    updateConfig = (patch) => {
      flushSync(() => {
        setConfig((prev) => ({ ...prev, ...patch }));
      });
    };

    return (
      <>
        <button id="trigger" type="button">
          Abrir
        </button>
        {config.open && (
          <Modal
            title="Diálogo de teste"
            description="Descrição do diálogo"
            onClose={() => {
              closes++;
              setConfig((prev) => ({ ...prev, open: false }));
            }}
            clickOutside={config.clickOutside}
            closeDisabled={config.closeDisabled}
            className="max-w-md"
          >
            <input id="modal-first" defaultValue="rascunho" />
            <button id="modal-inside" type="button">
              Dentro
            </button>
          </Modal>
        )}
      </>
    );
  }

  window.__e2e = {
    setModalConfig: (patch) => updateConfig?.(patch),
    getModalCloses: () => closes,
  };

  root.render(
    <StrictMode>
      <ModalHarness />
    </StrictMode>,
  );
} else if (fixture === "voice-provider") {
  const client = new QueryClient({ defaultOptions: { mutations: { retry: false } } });
  const provider: VoiceEngineProviderHealth = {
    providerId: "amazon_polly",
    displayName: "Amazon Polly",
    category: "tts",
    state: "configured",
    capabilities: {
      offline: false,
      streaming: true,
      supportsCustomModels: false,
      commercialOptIn: true,
      languages: ["pt-BR"],
      sampleRatesHz: [16000],
    },
    latencyMs: null,
    detail: null,
    lastError: null,
  };

  let closed = false;
  let setInitialExternal: ((patch: Partial<VoiceProviderConfig>) => void) | undefined;

  function VoiceProviderHarness() {
    const [initial, setInitial] = useState<VoiceProviderConfig>({
      category: "tts",
      providerId: "amazon_polly",
      enabled: true,
      endpointUrl: "https://polly.sa-east-1.amazonaws.com/v1/speech",
      region: "sa-east-1",
      voiceId: "Camila",
      timeoutMs: 8000,
      hasApiKey: true,
      updatedAt: null,
    });

    setInitialExternal = (patch) => {
      flushSync(() => {
        setInitial((prev) => ({ ...prev, ...patch }));
      });
    };

    return (
      <QueryClientProvider client={client}>
        <RemoteProviderForm
          provider={provider}
          guide={{ requirements: [], needsRegion: true }}
          initial={initial}
          onClose={() => {
            closed = true;
          }}
        />
      </QueryClientProvider>
    );
  }

  window.__e2e = {
    updateProviderInitial: (patch) => setInitialExternal?.(patch),
    wasProviderClosed: () => closed,
  };

  root.render(
    <StrictMode>
      <VoiceProviderHarness />
    </StrictMode>,
  );
} else if (fixture === "kws-models") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });

  const created: string[] = [];
  const revoked: string[] = [];
  const originalCreate = URL.createObjectURL.bind(URL);
  const originalRevoke = URL.revokeObjectURL.bind(URL);

  URL.createObjectURL = (blob) => {
    const url = originalCreate(blob);
    created.push(url);

    return url;
  };

  URL.revokeObjectURL = (url) => {
    revoked.push(url);
    originalRevoke(url);
  };

  window.__e2e = {
    invalidateModels: () =>
      client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true }),
    unmountAndCheckObjectUrls: () => {
      flushSync(() => {
        root.unmount();
      });
      client.clear();
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;

      const leaked = created.filter((url) => !revoked.includes(url)).length;

      return { created: created.length, leaked };
    },
  };

  root.render(
    <StrictMode>
      <MemoryRouter>
        <QueryClientProvider client={client}>
          <VoiceModelsSection />
          <VoiceSettings />
          <VoiceEngineTestLab />
        </QueryClientProvider>
      </MemoryRouter>
    </StrictMode>,
  );
}
