import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Cpu, Mic, Pencil, Play, Radio, RefreshCw, ShieldAlert, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { groupKwsModels } from "../../features/voice-triggers/kws-models";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { type MicRecordingHandle, startBrowserMicRecording } from "../../lib/audio-recorder";
import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type {
  VoiceEngineProviderHealth,
  VoiceEngineSessionSnapshot,
  VoiceModelInfo,
} from "../../types/voiceTriggers";
import {
  Alert,
  Button,
  Empty,
  FileInput,
  Panel,
  SectionHeading,
  StatusBadge,
  type StatusBadgeTone,
  TextField,
} from "../ui";
import { labelText, surface } from "../ui-styles";
import { ProviderConfigModal } from "./ProviderConfigModal";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

const providerStateBadge: Record<
  VoiceEngineProviderHealth["state"],
  {
    label: string;
    tone: StatusBadgeTone;
    pulse?: boolean;
  }
> = {
  operational: {
    label: "Operacional",
    tone: "success",
  },
  initialized: {
    label: "Inicializado",
    tone: "info",
  },
  configured: {
    label: "Configurado",
    tone: "primary",
  },
  registered: {
    label: "Registrado",
    tone: "neutral",
  },
  recovering: {
    label: "Recuperando",
    tone: "warning",
    pulse: true,
  },
  unavailable: {
    label: "Desativado",
    tone: "neutral",
  },
  failed: {
    label: "Requer atenção",
    tone: "danger",
  },
};

const categoryOrder: VoiceEngineProviderHealth["category"][] = ["vad", "kws", "stt", "tts"];

const categoryTitle: Record<VoiceEngineProviderHealth["category"], string> = {
  vad: "Detecção de voz (VAD)",
  kws: "Palavra de ativação (KWS)",
  stt: "Reconhecimento de fala (STT)",
  tts: "Texto para fala (TTS)",
};

export function VoiceEngineProviders() {
  const client = useQueryClient();
  const [editing, setEditing] = useState<VoiceEngineProviderHealth | null>(null);
  const { data, error, isFetching } = useQuery({
    ...resourceOptions<VoiceEngineProviderHealth[]>("/voice-triggers/engine/providers"),
    refetchInterval: 60_000,
    refetchIntervalInBackground: false,
  });

  return (
    <>
      <Panel aria-labelledby="voice-engine-providers-title">
        <SectionHeading
          id="voice-engine-providers-title"
          title="Serviços de voz"
          description="Clique no ícone de edição em qualquer serviço para ver o que é necessário, baixar modelos ou configurar credenciais."
        >
          <Button
            variant="subtle"
            icon
            aria-label="Atualizar serviços de voz"
            disabled={isFetching}
            onClick={() =>
              void client.invalidateQueries({
                queryKey: ["/voice-triggers/engine/providers"],
                exact: true,
              })
            }
          >
            <RefreshCw size={16} className={cx(isFetching && "motion-safe:animate-spin")} />
          </Button>
        </SectionHeading>
        {error && !data ? (
          <Empty>
            Não foi possível carregar os serviços de voz. Use Atualizar serviços de voz para tentar
            novamente.
          </Empty>
        ) : !data?.length ? (
          <p className="text-sm text-slate-400">Carregando serviços de voz…</p>
        ) : (
          <div className="grid min-w-0 grid-cols-1 gap-5 lg:grid-cols-2">
            {categoryOrder.map((category) => {
              const items = data
                .filter((p) => p.category === category)
                .sort((a, b) => {
                  const aOperational = a.state === "operational" || a.state === "initialized";
                  const bOperational = b.state === "operational" || b.state === "initialized";

                  if (aOperational !== bOperational) {
                    return aOperational ? -1 : 1;
                  }

                  return a.displayName.localeCompare(b.displayName, "pt-BR", {
                    sensitivity: "base",
                  });
                });

              if (items.length === 0) return null;

              return (
                <div
                  key={category}
                  className={cx(surface.inset, "min-w-0 max-h-fit overflow-hidden p-4")}
                >
                  <h4 className="mb-3 text-xs font-semibold uppercase tracking-wide text-slate-300">
                    {categoryTitle[category]}
                  </h4>
                  <ul className={surface.divideList}>
                    {items.map((item) => {
                      const isCommercialDisabled =
                        item.capabilities.commercialOptIn && item.state === "unavailable";

                      const badge: {
                        label: string;
                        tone: StatusBadgeTone;
                        pulse?: boolean;
                      } = isCommercialDisabled
                        ? {
                            label: "Desativado",
                            tone: "neutral",
                          }
                        : item.state === "unavailable"
                          ? {
                              label: "Indisponível",
                              tone: "warning",
                            }
                          : providerStateBadge[item.state];

                      return (
                        <li
                          key={`${item.category}-${item.providerId}`}
                          className="min-w-0 py-3 first:pt-0 last:pb-0"
                        >
                          <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
                            <div className="flex min-w-0 flex-1 items-start gap-2">
                              <Cpu size={15} className="mt-0.5 shrink-0 text-indigo-300" />
                              <strong className="min-w-0 flex-1 break-words text-sm text-slate-100">
                                {item.displayName}
                              </strong>
                            </div>
                            <div className="flex shrink-0 flex-wrap items-center gap-2 pl-6 sm:pl-0">
                              {item.capabilities.commercialOptIn && (
                                <StatusBadge
                                  tone="warning"
                                  size="sm"
                                  icon={<ShieldAlert size={11} />}
                                >
                                  Opt-in
                                </StatusBadge>
                              )}
                              <StatusBadge tone={badge.tone} pulse={badge.pulse}>
                                {badge.label}
                              </StatusBadge>
                              <Button
                                variant="subtle"
                                icon
                                aria-label={`Configurar ${item.displayName}`}
                                title={`Ativar ou configurar ${item.displayName}`}
                                onClick={() => setEditing(item)}
                              >
                                <Pencil size={14} />
                              </Button>
                            </div>
                          </div>
                          <div className="mt-1.5 min-w-0 break-words pl-6 text-xs text-slate-400">
                            <span>{item.capabilities.offline ? "Offline" : "Remoto HTTPS"}</span>
                            {item.latencyMs !== null && (
                              <span className="ml-2 tabular-nums">· {item.latencyMs} ms</span>
                            )}
                            {item.detail && (
                              <p className="mt-1 mb-2 break-words text-slate-400">{item.detail}</p>
                            )}
                            {item.diagnostic ? (
                              <VoiceDiagnosticAlert diagnostic={item.diagnostic} />
                            ) : (
                              item.lastError && (
                                <p className="mt-1 break-words text-rose-300">{item.lastError}</p>
                              )
                            )}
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
      {editing && <ProviderConfigModal provider={editing} onClose={() => setEditing(null)} />}
    </>
  );
}

export function VoiceEngineSessions() {
  const { data } = useQuery({
    ...resourceOptions<VoiceEngineSessionSnapshot[]>("/voice-triggers/engine/sessions"),
    refetchInterval: 30_000,
    refetchIntervalInBackground: false,
  });

  return (
    <Panel aria-labelledby="voice-engine-sessions-title">
      <SectionHeading
        id="voice-engine-sessions-title"
        title="Sessões de voz ativas"
        description="Acompanhe quem está falando com o bot em tempo real."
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

function VoiceEngineAudioTester() {
  const { data: models = [] } = useApi<VoiceModelInfo[]>("/voice-triggers/models");
  const kwsForm = useAppForm({ defaultValues: { word: "" } });
  const [wavBase64, setWavBase64] = useState<string | null>(null);
  const [wavName, setWavName] = useState<string | null>(null);
  const [recording, setRecording] = useState(false);
  const [micError, setMicError] = useState<string | null>(null);
  const recorderRef = useRef<MicRecordingHandle | null>(null);
  const audioGeneration = useRef(0);

  useEffect(() => {
    return () => {
      recorderRef.current?.cancel();
    };
  }, []);

  const sttTest = useMutation({
    mutationFn: () => {
      if (!wavBase64) return Promise.reject(new Error("Selecione um arquivo WAV primeiro"));

      return voiceTriggerApi.transcribeStandaloneStt({ audioBase64: wavBase64 });
    },
  });

  const kwsTest = useMutation({
    mutationFn: () => {
      if (!wavBase64) return Promise.reject(new Error("Selecione um arquivo WAV primeiro"));

      const word = kwsForm.getFieldValue("word");

      return voiceTriggerApi.testStandaloneKws({
        audioBase64: wavBase64,
        ...(word ? { provider: "native_kws", wakeWord: word } : {}),
      });
    },
  });

  const toggleMicRecording = async () => {
    setMicError(null);
    kwsTest.reset();
    sttTest.reset();
    audioGeneration.current++;
    if (!recording) {
      setWavBase64(null);
      setWavName(null);
    }

    if (recording && recorderRef.current) {
      const handle = recorderRef.current;
      recorderRef.current = null;
      setRecording(false);
      try {
        const result = await handle.stop();
        setWavBase64(result.base64);
        setWavName(`microfone (${result.durationMs} ms)`);
      } catch (err) {
        setMicError(err instanceof Error ? err.message : "Falha ao finalizar gravação.");
      }

      return;
    }

    try {
      const handle = await startBrowserMicRecording();
      recorderRef.current = handle;
      setRecording(true);
    } catch (err) {
      setMicError(err instanceof Error ? err.message : "Permissão de microfone negada.");
    }
  };

  return (
    <div className="grid gap-2 border-t border-[#2c3749] pt-4">
      <kwsForm.AppField name="word" listeners={{ onChange: () => kwsTest.reset() }}>
        {(field) => (
          <field.SelectInput id="lab-kws-word" label="Palavra de ativação para testar">
            <option value="">Modelo ativo nas configurações</option>
            {groupKwsModels(models.filter((model) => !model.validationError)).map(
              ({ word, samples }) => (
                <option key={word} value={word}>
                  {word} ({samples.length} amostras) · KWS nativo
                </option>
              ),
            )}
          </field.SelectInput>
        )}
      </kwsForm.AppField>
      <label className={labelText} htmlFor="engine-wav-upload">
        Testar reconhecimento de fala e palavra de ativação (microfone ou arquivo WAV)
      </label>
      <div className="flex flex-wrap items-center gap-2">
        <FileInput
          id="engine-wav-upload"
          variant="button"
          accept=".wav,audio/wav"
          label={wavName || "Selecionar arquivo .wav"}
          onFilesChange={(files) => {
            const file = files[0];

            if (!file) return;

            kwsTest.reset();
            sttTest.reset();
            setWavName(file.name);

            setWavBase64(null);

            const generation = ++audioGeneration.current;
            void readFileAsBase64(file)
              .then((audio) => {
                if (generation === audioGeneration.current) setWavBase64(audio);
              })
              .catch((error: unknown) => {
                if (generation === audioGeneration.current)
                  setMicError(error instanceof Error ? error.message : "Falha ao ler WAV");
              });
          }}
        />
        <Button
          type="button"
          variant={recording ? "danger" : "subtle"}
          onClick={() => void toggleMicRecording()}
        >
          {recording ? <Square size={14} /> : <Mic size={14} />}
          {recording ? "Parar gravação" : "Gravar microfone"}
        </Button>
        <Button
          type="button"
          variant="subtle"
          disabled={!wavBase64 || sttTest.isPending}
          onClick={() => sttTest.mutate()}
        >
          {sttTest.isPending ? "Transcrevendo…" : "Testar reconhecimento"}
        </Button>
        <Button
          type="button"
          variant="subtle"
          disabled={!wavBase64 || kwsTest.isPending}
          onClick={() => kwsTest.mutate()}
        >
          {kwsTest.isPending ? "Testando palavra de ativação…" : "Testar palavra de ativação"}
        </Button>
      </div>
      {micError && <Alert>{micError}</Alert>}
      {sttTest.isError && <VoiceDiagnosticAlert error={sttTest.error} />}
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
      {kwsTest.isError && <VoiceDiagnosticAlert error={kwsTest.error} />}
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
  );
}

export function VoiceEngineTestLab() {
  const [ttsText, setTtsText] = useState("Como posso ajudar?");
  const [audioDataUrl, setAudioDataUrl] = useState<string | null>(null);

  const ttsPreview = useMutation({
    mutationFn: () => voiceTriggerApi.synthesizeStandaloneTts({ text: ttsText }),
    onSuccess: (res) => {
      setAudioDataUrl(`data:${res.mimeType};base64,${res.audioBase64}`);
    },
  });

  return (
    <Panel aria-labelledby="voice-test-lab-title">
      <SectionHeading id="voice-test-lab-title" title="Testar voz" />

      <div className="grid gap-5">
        <div className="grid gap-2">
          <div className="flex flex-wrap gap-2">
            <TextField
              label="Testar voz do bot no navegador"
              id="engine-tts-preview-text"
              type="text"
              className="min-w-0 flex-1"
              value={ttsText}
              maxLength={500}
              tooltip="Ouça como a voz do bot soa e teste o reconhecimento de fala ou a palavra de ativação direto no navegador, sem depender do TeamSpeak."
              onChange={(event) => setTtsText(event.target.value)}
              placeholder="Digite uma frase para ouvir…"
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
          {ttsPreview.isError && <VoiceDiagnosticAlert error={ttsPreview.error} />}
          {ttsPreview.data?.diagnostic && (
            <VoiceDiagnosticAlert
              diagnostic={ttsPreview.data.diagnostic}
              fallbackProvider={ttsPreview.data.provider}
            />
          )}
          {audioDataUrl && (
            <div className="mt-1 grid gap-1">
              <audio controls src={audioDataUrl} className="h-9 w-full">
                <track kind="captions" label="Transcrição da síntese TTS" />
              </audio>
              {ttsPreview.data && (
                <span className="text-xs text-slate-400 tabular-nums">
                  Serviço: {ttsPreview.data.provider} · {ttsPreview.data.latencyMs} ms
                </span>
              )}
            </div>
          )}
        </div>

        <VoiceEngineAudioTester />
      </div>
    </Panel>
  );
}
