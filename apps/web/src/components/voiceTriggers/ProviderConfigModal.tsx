import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Download, Upload } from "lucide-react";
import { useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { useApi } from "../../hooks/useApi";
import { useVoiceModelDownloads, voiceModelDownloadKey } from "../../state/voice-model-downloads";
import type { VoiceEngineProviderHealth, VoiceModelInfo } from "../../types/voiceTriggers";
import { Modal } from "../Modal";
import { SelectField } from "../SelectField";
import { Alert, Button, FileInput } from "../ui";
import { RemoteProviderForm } from "./RemoteProviderForm";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

export type ProviderGuide = {
  requirements: string[];
  needsRegion?: boolean;
  needsApiKey?: boolean;
  voicePlaceholder?: string;
  regionPlaceholder?: string;
  apiKeyLabel?: string;
  localSettingsHint?: string;
};

const providerGuides: Record<string, ProviderGuide> = {
  elevenlabs: {
    requirements: [
      "Conta ElevenLabs com API Key ativa (xi-api-key).",
      "Voice ID da voz escolhida no painel da ElevenLabs.",
      "Endpoint HTTPS público (padrão já preenchido).",
    ],
    needsApiKey: true,
    apiKeyLabel: "ElevenLabs API Key",
    voicePlaceholder: "Ex.: 21m00Tcm4TlvDq8ikWAM (Rachel)",
  },
  azure_speech: {
    requirements: [
      "Recurso Azure AI Speech com Subscription Key ativa.",
      "Região do recurso (ex.: brazilsouth).",
      "Nome da voz neural (ex.: pt-BR-AntonioNeural ou pt-BR-FranciscaNeural).",
    ],
    needsApiKey: true,
    needsRegion: true,
    apiKeyLabel: "Azure Subscription Key",
    regionPlaceholder: "Ex.: brazilsouth",
    voicePlaceholder: "Ex.: pt-BR-AntonioNeural",
  },
  amazon_polly: {
    requirements: [
      "Access Key ID e Secret Access Key AWS com permissão polly:SynthesizeSpeech. Session Token quando temporário.",
      "Região AWS (ex.: sa-east-1).",
      "Voice ID suportada em pt-BR (ex.: Camila, Vitoria ou Thiago).",
    ],
    needsApiKey: true,
    needsRegion: true,
    apiKeyLabel: "AWS Access Key ID",
    regionPlaceholder: "Ex.: sa-east-1",
    voicePlaceholder: "Ex.: Camila",
  },
  custom_remote_tts: {
    requirements: [
      "Endpoint HTTPS público (endereços locais/privados são bloqueados por SSRF).",
      "Token / API Key opcional (se o serviço exigir autenticação).",
      "Identificador de voz opcional enviado na requisição.",
    ],
    needsApiKey: false,
    apiKeyLabel: "Bearer Token / API Key (opcional)",
    voicePlaceholder: "Ex.: pt-BR-default",
  },
  earshot: {
    requirements: [
      "Nativo em Rust puro (quantizado 8-bit com NEON/SIMD) — não exige modelos externos.",
      "Sempre operacional automaticamente.",
    ],
    localSettingsHint: "Gerenciado automaticamente na aba Visão Geral & Config.",
  },
  energy_vad: {
    requirements: [
      "VAD adaptativo por energia RMS em Rust puro (ultrabaixo CPU) — não exige modelos externos.",
      "Sempre operacional automaticamente como alternativa ao Earshot.",
    ],
    localSettingsHint: "Selecione o provider VAD desejado na aba Visão Geral & Config.",
  },
  native_kws: {
    requirements: [
      "Detector KWS acústico em Rust puro (MFCC + DTW, sem Python).",
      "Importe ao menos 1 amostra .wav da palavra de ativação (ex.: pentelho_1.wav).",
    ],
    localSettingsHint: "Importe uma amostra WAV e selecione KWS nativo nas configurações.",
  },
  vosk_kws: {
    requirements: [
      "Worker nativo Vosk disponível no servidor (sem Python).",
      "Modelo `vosk-model-small-pt-0.3` instalado localmente.",
    ],
    localSettingsHint:
      "Baixe o modelo Vosk abaixo ou ajuste a palavra de ativação na aba Visão Geral.",
  },
  whisper: {
    requirements: [
      "Compilado nativamente via `whisper-rs` em worker isolado (offline, sem Python).",
      "Ao menos um modelo GGML instalado (ex.: `ggml-base-q5_1.bin`).",
    ],
    localSettingsHint:
      "Escolha o modelo GGML abaixo e clique em Baixar para instalar direto daqui.",
  },
  vosk: {
    requirements: [
      "Worker nativo Vosk disponível no servidor (sem Python).",
      "Modelo Vosk pt-BR instalado localmente.",
    ],
    localSettingsHint: "Baixe o modelo Vosk abaixo ou selecione outro STT na aba Visão Geral.",
  },
  piper: {
    requirements: [
      "Binário `piper` disponível no servidor.",
      "Voz neural `.onnx` + `.onnx.json` instalada localmente.",
    ],
    localSettingsHint:
      "Baixe uma voz Piper abaixo ou configure velocidade/volume na aba Visão Geral.",
  },
  "espeak-ng": {
    requirements: [
      "Binário `espeak-ng` instalado no sistema (`apt install espeak-ng`).",
      "Usado como fallback offline quando habilitado nas configurações de TTS.",
    ],
    localSettingsHint: "Ative ou desative o fallback para eSpeak NG na aba Visão Geral & Config.",
  },
};

function catalogProviderFor(providerId: string): string | null {
  if (providerId === "whisper") return "whisper";
  if (providerId === "piper") return "piper";
  if (providerId === "vosk" || providerId === "vosk_kws") return "vosk";

  return null;
}

function readWavAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const payload = result.includes(",") ? (result.split(",")[1] ?? "") : result;

      resolve(payload);
    };

    reader.onerror = () => reject(new Error("Falha ao ler arquivo .wav"));
    reader.readAsDataURL(file);
  });
}

function NativeKwsQuickImport({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const [fileName, setFileName] = useState<string | null>(null);
  const [fileBase64, setFileBase64] = useState<string | null>(null);
  const [doneMsg, setDoneMsg] = useState<string | null>(null);

  const importMutation = useMutation({
    mutationFn: () => {
      if (!fileName || !fileBase64) {
        return Promise.reject(new Error("Selecione um arquivo .wav da palavra de ativação."));
      }

      return voiceTriggerApi.importKwsModel({ filename: fileName, dataBase64: fileBase64 });
    },
    onSuccess: (info) => {
      setDoneMsg(`Amostra "${info.id}" importada com sucesso.`);
      void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
      void client.invalidateQueries({
        queryKey: ["/voice-triggers/engine/providers"],
        exact: true,
      });
      void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
    },
  });

  return (
    <div className="grid gap-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <FileInput
          id="provider-kws-wav-input"
          variant="button"
          accept=".wav,audio/wav"
          label={fileName ?? "Selecionar amostra .wav (ex.: pentelho_1.wav)"}
          onFilesChange={(files) => {
            const file = files[0];

            if (!file) return;

            setDoneMsg(null);
            setFileName(file.name);

            void readWavAsBase64(file).then(setFileBase64);
          }}
        />
      </div>
      {importMutation.isError && <VoiceDiagnosticAlert error={importMutation.error} />}
      {doneMsg && <p className="text-xs text-emerald-400">{doneMsg}</p>}
      <div className="mt-1 flex flex-wrap justify-end gap-2">
        <Button
          type="button"
          disabled={!fileBase64 || importMutation.isPending}
          onClick={() => importMutation.mutate()}
        >
          <Upload size={14} />
          {importMutation.isPending ? "Importando…" : "Importar amostra"}
        </Button>
        <Button type="button" variant="subtle" onClick={onClose}>
          Fechar
        </Button>
      </div>
    </div>
  );
}

function isDownloadActive(status: string | undefined) {
  return status === "resolving" || status === "downloading" || status === "extracting";
}

function downloadButtonLabel(installed: boolean, busy: boolean) {
  if (installed) return "Instalado";
  if (busy) return "Baixando…";

  return "Baixar";
}

function CatalogModelQuickDownload({
  catalogProvider,
  onClose,
}: {
  catalogProvider: string;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const { data: allModels } = useApi<VoiceModelInfo[]>("/voice-triggers/models");
  const liveDownloads = useVoiceModelDownloads((state) => state.byKey);
  const upsertDownload = useVoiceModelDownloads((state) => state.upsert);

  const models = (allModels ?? []).filter((m) => m.provider === catalogProvider);
  const defaultId = (models.find((m) => !m.installed) ?? models[0])?.id ?? "";
  const [selectedId, setSelectedId] = useState("");
  const effectiveId = selectedId || defaultId;
  const selected = models.find((m) => m.id === effectiveId) ?? models[0];

  const activeDownload = selected
    ? (liveDownloads[voiceModelDownloadKey(selected.provider, selected.id)] ?? selected.download)
    : undefined;
  const isDownloading = isDownloadActive(activeDownload?.status);

  const installMutation = useMutation({
    mutationFn: (modelId: string) => voiceTriggerApi.installModel(modelId),
    onSuccess: (progress) => {
      upsertDownload(progress);
      void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
      void client.invalidateQueries({
        queryKey: ["/voice-triggers/engine/providers"],
        exact: true,
      });
      void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
    },
  });

  const busy = isDownloading || installMutation.isPending;

  return (
    <div className="grid gap-3">
      {models.length > 0 && (
        <label className="grid gap-1.5" htmlFor="provider-quick-model-select">
          <SelectField
            label="Modelo para instalação rápida"
            id="provider-quick-model-select"
            value={effectiveId}
            onChange={(event) => setSelectedId(event.target.value)}
            disabled={isDownloading}
          >
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name} ({m.sizeLabel}){m.installed ? " · Instalado" : ""}
              </option>
            ))}
          </SelectField>
        </label>
      )}

      {isDownloading && activeDownload && (
        <div className="grid gap-1.5 rounded-lg border border-[#2c3749] bg-[#101620] p-2.5 text-xs">
          <div className="flex items-center justify-between text-slate-200">
            <span className="truncate">{activeDownload.stage}</span>
            <span className="font-medium tabular-nums">{activeDownload.percent}%</span>
          </div>
          <div className="h-1.5 overflow-hidden rounded-full bg-[#232d3f]">
            <div
              className="h-full bg-indigo-500 transition-all"
              style={{ width: `${Math.min(100, Math.max(0, activeDownload.percent))}%` }}
            />
          </div>
        </div>
      )}

      {installMutation.isError && <VoiceDiagnosticAlert error={installMutation.error} />}

      <div className="mt-1 flex flex-wrap justify-end gap-2">
        {selected && (
          <Button
            type="button"
            disabled={selected.installed || busy}
            onClick={() => installMutation.mutate(selected.id)}
          >
            <Download size={14} />
            {downloadButtonLabel(selected.installed, busy)}
          </Button>
        )}
        <Button type="button" variant="subtle" onClick={onClose}>
          Fechar
        </Button>
      </div>
    </div>
  );
}

export function ProviderConfigModal({
  provider,
  onClose,
}: {
  provider: VoiceEngineProviderHealth;
  onClose: () => void;
}) {
  const isRemote = provider.capabilities.commercialOptIn || !provider.capabilities.offline;
  const guide = providerGuides[provider.providerId] ?? {
    requirements: ["Verifique as configurações e modelos instalados para este provider."],
  };

  const configQuery = useQuery({
    queryKey: ["voice-provider-config", provider.category, provider.providerId],
    queryFn: ({ signal }) =>
      voiceTriggerApi.getProviderConfig(provider.category, provider.providerId, signal),
    enabled: isRemote,
  });

  return (
    <Modal
      title={`Configurar ${provider.displayName}`}
      description={`${provider.category.toUpperCase()} · ${provider.capabilities.offline ? "Local Offline" : "Remoto HTTPS"}`}
      onClose={onClose}
      className="max-w-lg"
    >
      <div className="rounded-lg border border-[#2c3749] bg-[#101620] p-3">
        <p className="text-xs font-semibold uppercase tracking-wide text-slate-300">
          O que é necessário para funcionar
        </p>
        <ul className="mt-2 grid gap-1.5 text-xs text-slate-300">
          {guide.requirements.map((req) => (
            <li key={req} className="flex items-start gap-2">
              <CheckCircle2 size={14} className="mt-0.5 shrink-0 text-indigo-400" />
              <span>{req}</span>
            </li>
          ))}
        </ul>
      </div>

      {!isRemote ? (
        <div className="mt-4 grid gap-3">
          {provider.detail && (
            <p className="text-xs text-slate-300">
              <strong>Estado atual:</strong> {provider.detail}
            </p>
          )}
          {provider.diagnostic ? (
            <VoiceDiagnosticAlert diagnostic={provider.diagnostic} />
          ) : (
            provider.lastError && <Alert>{provider.lastError}</Alert>
          )}
          {guide.localSettingsHint && (
            <p className="text-xs text-slate-400">{guide.localSettingsHint}</p>
          )}
          {provider.providerId === "native_kws" ? (
            <NativeKwsQuickImport onClose={onClose} />
          ) : catalogProviderFor(provider.providerId) ? (
            <CatalogModelQuickDownload
              catalogProvider={catalogProviderFor(provider.providerId) ?? ""}
              onClose={onClose}
            />
          ) : (
            <div className="mt-2 flex flex-wrap justify-end gap-2">
              <Button variant="subtle" onClick={onClose}>
                Fechar
              </Button>
            </div>
          )}
        </div>
      ) : !configQuery.data ? (
        <p className="mt-4 text-sm text-slate-400">Carregando configuração do provider…</p>
      ) : (
        <RemoteProviderForm
          provider={provider}
          guide={guide}
          initial={configQuery.data}
          onClose={onClose}
        />
      )}
    </Modal>
  );
}
