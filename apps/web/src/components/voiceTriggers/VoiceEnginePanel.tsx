import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Cpu, Play, Radio, RefreshCw, ShieldAlert, Upload } from "lucide-react";
import { useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type {
  VoiceEngineProviderHealth,
  VoiceEngineSessionSnapshot,
} from "../../types/voiceTriggers";
import { Alert, Button, Empty, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

const providerStateBadge: Record<
  VoiceEngineProviderHealth["state"],
  { label: string; className: string }
> = {
  operational: { label: "Operacional", className: "border-emerald-700 text-emerald-300" },
  initialized: { label: "Inicializado", className: "border-sky-700 text-sky-300" },
  configured: { label: "Configurado", className: "border-indigo-700 text-indigo-300" },
  registered: { label: "Registrado", className: "border-slate-600 text-slate-300" },
  recovering: { label: "Recuperando", className: "border-amber-700 text-amber-300" },
  unavailable: { label: "Indisponível", className: "border-slate-600 text-slate-400" },
  failed: { label: "Falha", className: "border-rose-700 text-rose-300" },
};

const categoryOrder: VoiceEngineProviderHealth["category"][] = ["vad", "kws", "stt", "tts"];

const categoryTitle: Record<VoiceEngineProviderHealth["category"], string> = {
  vad: "VAD",
  kws: "Wake Word (KWS)",
  stt: "Speech-to-Text (STT)",
  tts: "Text-to-Speech (TTS)",
};

export function VoiceEngineProviders() {
  const client = useQueryClient();
  const { data, error, isFetching } = useQuery({
    ...resourceOptions<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers"),
    refetchInterval: 30_000,
  });

  return (
    <Panel className="mt-4" aria-labelledby="voice-engine-providers-title">
      <SectionHeading
        id="voice-engine-providers-title"
        title="Voice Engine — Providers"
        description="Saúde real e capacidades por categoria (independente do TeamSpeak)."
      >
        <Button
          variant="subtle"
          icon
          aria-label="Atualizar providers do Voice Engine"
          disabled={isFetching}
          onClick={() =>
            void client.invalidateQueries({
              queryKey: ["/voice-triggers/engine/providers"],
              exact: true,
            })
          }
        >
          <RefreshCw size={16} className={cx(isFetching && "animate-spin")} />
        </Button>
      </SectionHeading>
      {error && !data ? (
        <Empty>Não foi possível consultar os providers do Voice Engine.</Empty>
      ) : !data?.length ? (
        <p className="text-sm text-slate-400">Consultando providers…</p>
      ) : (
        <div className="grid gap-4">
          {categoryOrder.map((category) => {
            const items = data.filter((p) => p.category === category);
            if (items.length === 0) return null;

            return (
              <div key={category}>
                <h4 className="mb-2 text-xs font-semibold uppercase tracking-wide text-slate-400">
                  {categoryTitle[category]}
                </h4>
                <ul className="divide-y divide-[#2c3749] rounded-lg border border-[#2c3749] px-3">
                  {items.map((item) => {
                    const badge = providerStateBadge[item.state];

                    return (
                      <li key={`${item.category}-${item.providerId}`} className="py-2.5">
                        <div className="flex flex-wrap items-center gap-2">
                          <Cpu size={15} className="shrink-0 text-indigo-300" />
                          <strong className="min-w-0 flex-1 truncate text-sm text-slate-100">
                            {item.displayName}
                          </strong>
                          {item.capabilities.commercialOptIn && (
                            <span className="inline-flex items-center gap-1 rounded-full border border-amber-700/70 px-2 py-0.5 text-[11px] text-amber-300">
                              <ShieldAlert size={11} />
                              Opt-in comercial
                            </span>
                          )}
                          <span
                            className={cx(
                              "rounded-full border px-2 py-0.5 text-xs",
                              badge.className,
                            )}
                          >
                            {badge.label}
                          </span>
                        </div>
                        <div className="mt-1 pl-6 text-xs text-slate-400">
                          <span>{item.capabilities.offline ? "Offline" : "Remoto HTTPS"}</span>
                          {item.latencyMs !== null && (
                            <span className="ml-2 tabular-nums">· {item.latencyMs} ms</span>
                          )}
                          {item.detail && <span className="ml-2">· {item.detail}</span>}
                          {item.lastError && <p className="mt-1 text-rose-300">{item.lastError}</p>}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              </div>
            );
          })}
        </div>
      )}
    </Panel>
  );
}

export function VoiceEngineSessions() {
  const { data } = useQuery({
    ...resourceOptions<VoiceEngineSessionSnapshot[]>("/voice-triggers/engine/sessions"),
    refetchInterval: 10_000,
  });

  return (
    <Panel className="mt-4" aria-labelledby="voice-engine-sessions-title">
      <SectionHeading
        id="voice-engine-sessions-title"
        title="Sessões de voz ativas"
        description="Estado da máquina de sessões por usuário e origem."
      />
      {!data?.length ? (
        <Empty>Nenhuma sessão de voz ativa no momento.</Empty>
      ) : (
        <ul className="divide-y divide-[#2c3749]">
          {data.map((session) => (
            <li key={session.sessionId} className="flex items-center gap-3 py-2.5 text-xs">
              <Radio size={15} className="shrink-0 text-emerald-400" />
              <div className="min-w-0 flex-1">
                <strong className="block truncate text-slate-100">{session.state}</strong>
                <span className="text-slate-400">
                  STT: {session.selectedSttProvider} · Comandos: {session.executedCommands}
                </span>
              </div>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

function readFileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const payload = result.includes(",") ? (result.split(",")[1] ?? "") : result;

      resolve(payload);
    };

    reader.onerror = () => reject(new Error("Falha ao ler arquivo WAV"));
    reader.readAsDataURL(file);
  });
}

export function VoiceEngineTestLab() {
  const [ttsText, setTtsText] = useState("Como posso ajudar?");
  const [audioDataUrl, setAudioDataUrl] = useState<string | null>(null);
  const [wavBase64, setWavBase64] = useState<string | null>(null);
  const [wavName, setWavName] = useState<string | null>(null);

  const ttsPreview = useMutation({
    mutationFn: () => voiceTriggerApi.synthesizeStandaloneTts({ text: ttsText }),
    onSuccess: (res) => {
      setAudioDataUrl(`data:${res.mimeType};base64,${res.audioBase64}`);
    },
  });

  const sttTest = useMutation({
    mutationFn: () => {
      if (!wavBase64) return Promise.reject(new Error("Selecione um arquivo WAV primeiro"));

      return voiceTriggerApi.transcribeStandaloneStt({ audioBase64: wavBase64 });
    },
  });

  const kwsTest = useMutation({
    mutationFn: () => {
      if (!wavBase64) return Promise.reject(new Error("Selecione um arquivo WAV primeiro"));

      return voiceTriggerApi.testStandaloneKws({ audioBase64: wavBase64 });
    },
  });

  return (
    <Panel className="mt-4" aria-labelledby="voice-test-lab-title">
      <SectionHeading
        id="voice-test-lab-title"
        title="Laboratório do Voice Engine"
        description="Teste TTS no navegador e STT/KWS com arquivo WAV sem depender do TeamSpeak."
      />

      <div className="grid gap-5">
        <div className="grid gap-2">
          <label className={labelText} htmlFor="engine-tts-preview-text">
            Testar síntese TTS no navegador
          </label>
          <div className="flex flex-wrap gap-2">
            <input
              id="engine-tts-preview-text"
              type="text"
              className={cx(field, "min-w-0 flex-1")}
              value={ttsText}
              maxLength={500}
              onChange={(event) => setTtsText(event.target.value)}
              placeholder="Digite uma frase para sintetizar…"
            />
            <Button
              type="button"
              disabled={ttsPreview.isPending || !ttsText.trim()}
              onClick={() => ttsPreview.mutate()}
            >
              <Play size={15} />
              {ttsPreview.isPending ? "Gerando…" : "Ouvir"}
            </Button>
          </div>
          {ttsPreview.isError && <Alert>{ttsPreview.error.message}</Alert>}
          {audioDataUrl && (
            <div className="mt-1 grid gap-1">
              <audio controls src={audioDataUrl} className="h-9 w-full">
                <track kind="captions" label="Transcrição da síntese TTS" />
              </audio>
              {ttsPreview.data && (
                <span className="text-xs text-slate-400 tabular-nums">
                  Provider: {ttsPreview.data.provider} · {ttsPreview.data.latencyMs} ms
                </span>
              )}
            </div>
          )}
        </div>

        <div className="grid gap-2 border-t border-[#2c3749] pt-4">
          <label className={labelText} htmlFor="engine-wav-upload">
            Testar STT e Wake Word com arquivo WAV (PCM 16-bit)
          </label>
          <div className="flex flex-wrap items-center gap-2">
            <label
              htmlFor="engine-wav-upload"
              className="inline-flex cursor-pointer items-center gap-2 rounded-lg border border-[#3a4860] px-3 py-2 text-xs font-medium text-slate-200 hover:bg-[#232d3f]"
            >
              <Upload size={14} />
              {wavName ? wavName : "Selecionar arquivo .wav"}
            </label>
            <input
              id="engine-wav-upload"
              type="file"
              accept=".wav,audio/wav"
              className="sr-only"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (!file) return;
                setWavName(file.name);
                void readFileAsBase64(file).then(setWavBase64);
              }}
            />
            <Button
              type="button"
              variant="subtle"
              disabled={!wavBase64 || sttTest.isPending}
              onClick={() => sttTest.mutate()}
            >
              {sttTest.isPending ? "Transcrevendo…" : "Testar STT"}
            </Button>
            <Button
              type="button"
              variant="subtle"
              disabled={!wavBase64 || kwsTest.isPending}
              onClick={() => kwsTest.mutate()}
            >
              {kwsTest.isPending ? "Testando KWS…" : "Testar KWS"}
            </Button>
          </div>
          {sttTest.isError && <Alert>{sttTest.error.message}</Alert>}
          {sttTest.data && (
            <div className="rounded-lg border border-[#2c3749] bg-[#141a24] p-3 text-xs text-slate-200">
              <strong className="block text-indigo-300">
                STT ({sttTest.data.provider} · {sttTest.data.model})
              </strong>
              <p className="mt-1">{sttTest.data.text || "(vazio / silêncio)"}</p>
              <span className="mt-1 block text-slate-400 tabular-nums">
                Entrada: {sttTest.data.inputSampleRateHz} Hz · {sttTest.data.durationMs} ms ·{" "}
                {sttTest.data.latencyMs} ms
              </span>
            </div>
          )}
          {kwsTest.isError && <Alert>{kwsTest.error.message}</Alert>}
          {kwsTest.data && (
            <div className="rounded-lg border border-[#2c3749] bg-[#141a24] p-3 text-xs text-slate-200">
              <strong className="block text-indigo-300">
                KWS ({kwsTest.data.providerId}) —{" "}
                {kwsTest.data.detected ? "Wake word detectada" : "Não detectada"}
              </strong>
              <span className="mt-1 block text-slate-400 tabular-nums">
                Score:{" "}
                {kwsTest.data.score === null
                  ? "desconhecido (rejeitado)"
                  : `${Math.round(kwsTest.data.score * 100)}%`}{" "}
                · {kwsTest.data.latencyMs} ms
              </span>
            </div>
          )}
        </div>
      </div>
    </Panel>
  );
}
