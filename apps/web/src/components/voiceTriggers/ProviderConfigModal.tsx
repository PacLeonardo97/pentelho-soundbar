import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, KeyRound, ShieldAlert, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { cx } from "../../lib/class-names";
import type { VoiceEngineProviderHealth, VoiceProviderConfig } from "../../types/voiceTriggers";
import { Alert, Button } from "../ui";
import { field, labelText } from "../ui-styles";

type ProviderGuide = {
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
      "Credencial de acesso AWS autorizada para Amazon Polly.",
      "Região AWS (ex.: sa-east-1).",
      "Voice ID suportada em pt-BR (ex.: Camila, Vitória ou Thiago).",
    ],
    needsApiKey: true,
    needsRegion: true,
    apiKeyLabel: "AWS Access Key / Token",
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
  vosk_kws: {
    requirements: [
      "Pacote Python `vosk` disponível no runtime.",
      "Modelo `vosk-model-small-pt-0.3` instalado na página Modelos.",
    ],
    localSettingsHint: "Configure palavra de ativação e política na aba Visão Geral & Config.",
  },
  whisper: {
    requirements: [
      "Compilado nativamente via `whisper-rs` (offline, sem Python).",
      "Ao menos um modelo GGML instalado (ex.: `ggml-base-q5_1.bin`) na página Modelos.",
    ],
    localSettingsHint: "Selecione o modelo e threads CPU na aba Visão Geral & Config.",
  },
  vosk: {
    requirements: [
      "Pacote Python `vosk` disponível no runtime.",
      "Modelo Vosk pt-BR instalado na página Modelos.",
    ],
    localSettingsHint: "Selecione Vosk como provider STT na aba Visão Geral & Config.",
  },
  piper: {
    requirements: [
      "Binário `piper` instalado no container/venv.",
      "Voz neural `.onnx` + `.onnx.json` instalada na página Modelos (ex.: `pt-BR-razo-medium`).",
    ],
    localSettingsHint: "Selecione a voz, velocidade e volume na aba Visão Geral & Config.",
  },
  "espeak-ng": {
    requirements: [
      "Binário `espeak-ng` instalado no sistema (`apt install espeak-ng`).",
      "Usado como fallback offline quando habilitado nas configurações de TTS.",
    ],
    localSettingsHint: "Ative ou desative o fallback para eSpeak NG na aba Visão Geral & Config.",
  },
};

function RemoteProviderForm({
  provider,
  guide,
  initial,
  onClose,
}: {
  provider: VoiceEngineProviderHealth;
  guide: ProviderGuide;
  initial: VoiceProviderConfig;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [enabled, setEnabled] = useState(initial.enabled);
  const [endpointUrl, setEndpointUrl] = useState(initial.endpointUrl);
  const [apiKey, setApiKey] = useState("");
  const [clearApiKey, setClearApiKey] = useState(false);
  const [region, setRegion] = useState(initial.region ?? "");
  const [voiceId, setVoiceId] = useState(initial.voiceId ?? "");
  const [timeoutMs, setTimeoutMs] = useState(initial.timeoutMs || 8000);

  useEffect(() => {
    setEnabled(initial.enabled);
    setEndpointUrl(initial.endpointUrl);
    setRegion(initial.region ?? "");
    setVoiceId(initial.voiceId ?? "");
    setTimeoutMs(initial.timeoutMs || 8000);
    setApiKey("");
    setClearApiKey(false);
  }, [initial]);

  const saveMutation = useMutation({
    mutationFn: () =>
      voiceTriggerApi.saveProviderConfig(provider.category, provider.providerId, {
        enabled,
        endpointUrl,
        apiKey: apiKey.trim() || undefined,
        clearApiKey,
        region: region.trim() || undefined,
        voiceId: voiceId.trim() || undefined,
        timeoutMs,
      }),
    onSuccess: () => {
      void client.invalidateQueries({
        queryKey: ["/voice-triggers/engine/providers"],
        exact: true,
      });
      void client.invalidateQueries({
        queryKey: ["voice-provider-config", provider.category, provider.providerId],
        exact: true,
      });
      onClose();
    },
  });

  const apiKeyPlaceholder =
    initial.hasApiKey && !clearApiKey
      ? "Chave já salva no servidor (deixe vazio para manter)"
      : "Cole sua chave secreta aqui";

  return (
    <form
      className="mt-4 grid gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        saveMutation.mutate();
      }}
    >
      <div className="flex items-center justify-between gap-3 rounded-lg border border-[#2c3749] bg-[#101620] px-3 py-2.5">
        <label htmlFor="provider-enabled-toggle" className="cursor-pointer">
          <span className="block text-sm font-medium text-slate-100">Ativar este provider</span>
          <span className="text-xs text-slate-400">
            Providers comerciais/remotos começam desativados por padrão (opt-in explícito).
          </span>
        </label>
        <input
          id="provider-enabled-toggle"
          type="checkbox"
          checked={enabled}
          onChange={(event) => setEnabled(event.target.checked)}
          className="size-4 accent-indigo-500"
        />
      </div>

      <label className="grid gap-1.5" htmlFor="provider-endpoint-url">
        <span className={labelText}>Endpoint URL (HTTPS obrigatório)</span>
        <input
          id="provider-endpoint-url"
          type="url"
          className={field}
          value={endpointUrl}
          onChange={(event) => setEndpointUrl(event.target.value)}
          placeholder="https://..."
          required={enabled}
        />
      </label>

      <label className="grid gap-1.5" htmlFor="provider-api-key">
        <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
          <KeyRound size={13} />
          {guide.apiKeyLabel ?? "API Key / Credencial"}
        </span>
        <input
          id="provider-api-key"
          type="password"
          autoComplete="off"
          className={field}
          value={apiKey}
          onChange={(event) => {
            setApiKey(event.target.value);
            if (event.target.value) setClearApiKey(false);
          }}
          placeholder={apiKeyPlaceholder}
        />
        {initial.hasApiKey && (
          <div className="flex items-center justify-between text-xs">
            <span className="text-emerald-400">
              {clearApiKey
                ? "A chave salva será removida ao salvar."
                : "Credencial já armazenada (nunca exibida em texto puro)."}
            </span>
            <button
              type="button"
              className="text-rose-300 hover:underline"
              onClick={() => setClearApiKey((prev) => !prev)}
            >
              {clearApiKey ? "Desfazer remoção" : "Remover chave"}
            </button>
          </div>
        )}
      </label>

      <div className="grid gap-3 sm:grid-cols-2">
        {guide.needsRegion && (
          <label className="grid gap-1.5" htmlFor="provider-region">
            <span className={labelText}>Região</span>
            <input
              id="provider-region"
              type="text"
              className={field}
              value={region}
              onChange={(event) => setRegion(event.target.value)}
              placeholder={guide.regionPlaceholder ?? "Ex.: brazilsouth"}
            />
          </label>
        )}
        <label className="grid gap-1.5" htmlFor="provider-voice-id">
          <span className={labelText}>Voice ID / Nome da Voz</span>
          <input
            id="provider-voice-id"
            type="text"
            className={field}
            value={voiceId}
            onChange={(event) => setVoiceId(event.target.value)}
            placeholder={guide.voicePlaceholder ?? "Ex.: default"}
          />
        </label>
        <label className="grid gap-1.5" htmlFor="provider-timeout">
          <span className={labelText}>Timeout (ms)</span>
          <input
            id="provider-timeout"
            type="number"
            min={1000}
            max={60000}
            step={500}
            className={field}
            value={timeoutMs}
            onChange={(event) => setTimeoutMs(Number(event.target.value) || 8000)}
          />
        </label>
      </div>

      {enabled && (
        <p className="flex items-center gap-1.5 text-xs text-amber-300">
          <ShieldAlert size={14} className="shrink-0" />
          Endereços locais/internos são bloqueados automaticamente contra SSRF.
        </p>
      )}

      {saveMutation.isError && <Alert>{saveMutation.error.message}</Alert>}

      <div className="mt-1 flex justify-end gap-2">
        <Button type="button" variant="subtle" onClick={onClose}>
          Cancelar
        </Button>
        <Button type="submit" disabled={saveMutation.isPending}>
          {saveMutation.isPending ? "Salvando…" : "Salvar configuração"}
        </Button>
      </div>
    </form>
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
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
      aria-labelledby="provider-modal-title"
    >
      <div className="w-full max-w-lg rounded-xl border border-[#2c3749] bg-[#161d29] p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3 border-b border-[#2c3749] pb-3">
          <div>
            <h3 id="provider-modal-title" className="text-base font-semibold text-slate-100">
              Configurar {provider.displayName}
            </h3>
            <p className="mt-0.5 text-xs uppercase text-slate-400">
              {provider.category} ·{" "}
              {provider.capabilities.offline ? "Local Offline" : "Remoto HTTPS"}
            </p>
          </div>
          <Button variant="subtle" icon aria-label="Fechar modal" onClick={onClose}>
            <X size={16} />
          </Button>
        </div>

        <div className="mt-4 rounded-lg border border-[#2c3749] bg-[#101620] p-3">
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
            {provider.lastError && <Alert>{provider.lastError}</Alert>}
            {guide.localSettingsHint && (
              <p className="text-xs text-slate-400">{guide.localSettingsHint}</p>
            )}
            <div className="mt-2 flex flex-wrap justify-end gap-2">
              {provider.capabilities.supportsCustomModels && (
                <Link
                  to="/voice-models"
                  className="inline-flex items-center rounded-lg bg-indigo-600 px-3 py-2 text-xs font-medium text-white hover:bg-indigo-500"
                >
                  Gerenciar modelos instalados
                </Link>
              )}
              <Button variant="subtle" onClick={onClose}>
                Fechar
              </Button>
            </div>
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
      </div>
    </div>
  );
}
