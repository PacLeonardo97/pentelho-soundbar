import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { Link } from "react-router-dom";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { groupKwsModels, kwsWord } from "../../features/voice-triggers/kws-models";
import { voiceSettingsSchema } from "../../features/voice-triggers/schema";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { sanitizeTechnicalError } from "../../lib/error-display";
import type {
  VoiceEngineProviderHealth,
  VoiceModelInfo,
  VoiceSettings as Settings,
} from "../../types/voiceTriggers";
import { Alert, Button, Panel, SectionHeading } from "../ui";

const ELEVENLABS_MODELS = [
  { id: "eleven_flash_v2_5", name: "Eleven Flash v2.5 (Baixa latência · pt-BR)" },
  { id: "eleven_multilingual_v2", name: "Eleven Multilingual v2 (Alta qualidade)" },
  { id: "eleven_turbo_v2_5", name: "Eleven Turbo v2.5" },
  { id: "eleven_v3", name: "Eleven v3" },
] as const;

const REMOTE_TTS_DEFAULTS: Record<string, { model: string; voice: string; voiceHint: string }> = {
  elevenlabs: {
    model: "eleven_flash_v2_5",
    voice: "21m00Tcm4TlvDq8ikWAM",
    voiceHint: "Identificador da voz (Voice ID) configurado na aba Serviços de voz.",
  },
  azure_speech: {
    model: "neural",
    voice: "pt-BR-FranciscaNeural",
    voiceHint: "Nome da voz do Azure Speech (ex.: pt-BR-AntonioNeural).",
  },
  amazon_polly: {
    model: "neural",
    voice: "Camila",
    voiceHint: "Nome da voz do Amazon Polly em português (ex.: Camila, Vitória ou Thiago).",
  },
  custom_remote_tts: {
    model: "default",
    voice: "default",
    voiceHint: "Identificador de voz enviado ao serviço externo configurado.",
  },
};

function isTtsProviderSelectable(provider: VoiceEngineProviderHealth) {
  if (provider.capabilities.offline) return true;

  return (
    provider.state === "configured" ||
    provider.state === "operational" ||
    provider.state === "initialized"
  );
}

export function VoiceSettings() {
  const { data, error } = useApi<Settings>("/voice-triggers/settings");
  const { data: models } = useApi<VoiceModelInfo[]>("/voice-triggers/models");
  const { data: engineProviders } = useApi<VoiceEngineProviderHealth[]>(
    "/voice-triggers/engine/providers",
  );

  if (error && !data)
    return (
      <Alert>
        Não foi possível carregar as configurações de voz. Recarregue a página e tente novamente.
        <details className="mt-1">
          <summary className="cursor-pointer font-medium">Detalhes técnicos</summary>
          <p className="mt-1 break-words font-mono text-xs">
            {sanitizeTechnicalError(error.message)}
          </p>
        </details>
      </Alert>
    );
  if (!data)
    return (
      <Panel>
        <p className="text-sm text-slate-400">Carregando configurações de voz…</p>
      </Panel>
    );

  return (
    <VoiceSettingsForm
      initial={data}
      models={models ?? []}
      ttsProviders={(engineProviders ?? []).filter((p) => p.category === "tts")}
    />
  );
}

function useVoiceSettingsForm(defaults: Settings, onSave: (value: Settings) => Promise<Settings>) {
  return useAppForm({
    defaultValues: defaults,
    validators: { onSubmit: voiceSettingsSchema },
    onSubmit: async ({ value }) => {
      try {
        await onSave(value);
      } catch {
        /* O erro da mutação é exibido abaixo. */
      }
    },
  });
}

type VoiceSettingsFormApi = ReturnType<typeof useVoiceSettingsForm>;

function VoiceSettingsForm({
  initial,
  models,
  ttsProviders,
}: {
  initial: Settings;
  models: VoiceModelInfo[];
  ttsProviders: VoiceEngineProviderHealth[];
}) {
  const client = useQueryClient();
  const defaults = useRef<Settings>({
    ...initial,
    wakeWordProvider: initial.wakeWordProvider ?? "vosk",
    wakeWordModel: initial.wakeWordModel ?? "vosk-model-small-pt-0.3",
    whisperThreads: initial.whisperThreads ?? 2,
    unrecognizedResponseTts: initial.unrecognizedResponseTts ?? "não entendi",
    vadProvider: initial.vadProvider ?? "earshot",
    activationPolicy: initial.activationPolicy ?? "isolated",
    ttsFallbackEnabled: initial.ttsFallbackEnabled ?? true,
    maxConcurrentSessions: initial.maxConcurrentSessions ?? 4,
  }).current;
  const save = useMutation({
    mutationFn: voiceTriggerApi.saveSettings,
    onSuccess: (settings) => {
      client.setQueryData(["/voice-triggers/settings"], settings);
      void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
      void client.invalidateQueries({ queryKey: ["/voice-triggers/providers"], exact: true });
      void client.invalidateQueries({
        queryKey: ["/voice-triggers/engine/providers"],
        exact: true,
      });
      void client.invalidateQueries({ queryKey: ["/voice-triggers/models"], exact: true });
    },
  });
  const form = useVoiceSettingsForm(defaults, (value) => save.mutateAsync(value));

  const installedWakeWordModels = [
    ...models.filter((m) => m.installed && m.provider === "vosk"),
    ...groupKwsModels(models.filter((model) => !model.validationError)).map(
      ({ word, samples }) => ({
        ...(samples.find((sample) => sample.id === initial.wakeWordModel) ?? samples[0]!),
        name: `${word} (${samples.length} amostras)`,
      }),
    ),
  ];

  return (
    <Panel
      as="form"
      aria-labelledby="voice-settings-title"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <div className="mb-4 flex flex-wrap items-start justify-between gap-3">
        <SectionHeading
          id="voice-settings-title"
          title="Configurações de voz"
          description="O bot escuta o áudio do canal quando os comandos de voz estão ativados. Esta tela não usa o microfone do navegador."
        />
        <Link
          to="/voice-triggers?tab=models"
          className="text-xs font-medium text-indigo-300 transition-colors hover:text-indigo-200 hover:underline"
        >
          Gerenciar ou instalar modelos →
        </Link>
      </div>
      <div className="grid gap-6">
        <form.AppField name="enabled">
          {(input) => (
            <input.SwitchInput
              id="voice-enabled"
              label="Ativar comandos de voz"
              description="Permite que o bot processe comandos mesmo com esta página fechada."
              tooltip="Ativa ou pausa o reconhecimento de voz no servidor. Começa desativado por padrão por privacidade; o bot só processa áudio no TeamSpeak quando ligado."
            />
          )}
        </form.AppField>

        <section
          className="grid gap-3 border-t border-[#2c3749] pt-6"
          aria-labelledby="voice-detection-title"
        >
          <h3 id="voice-detection-title" className="text-sm font-semibold text-slate-200">
            Detecção de voz
          </h3>
          <p className="text-sm text-slate-300">
            Identifica trechos de fala antes de procurar a palavra de ativação.
          </p>
          <div className="min-w-0">
            <form.AppField name="vadProvider">
              {(input) => (
                <input.SelectInput
                  label="Detecção de voz"
                  tooltip="Identifica automaticamente quando alguém começa e termina de falar no canal, ignorando silêncio e ruído de fundo antes de reconhecer comandos. (Motor local: Earshot 2.x)"
                  id="voice-vad-provider"
                >
                  <option value="earshot">Earshot (detecção de voz local)</option>
                </input.SelectInput>
              )}
            </form.AppField>
          </div>
        </section>

        <section className="border-t border-[#2c3749] pt-6" aria-labelledby="wake-word-title">
          <h3
            id="wake-word-title"
            className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400"
          >
            Palavra de ativação
          </h3>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-2">
            <div className="min-w-0">
              <form.AppField
                name="wakeWordProvider"
                listeners={{
                  onChange: ({ value }) => {
                    const provider = value === "vosk" || value === "vosk_kws" ? "vosk" : value;
                    const native = installedWakeWordModels.find(
                      (model) => model.provider === provider,
                    );
                    if (provider === "native_kws" && native)
                      form.setFieldValue("wakeWord", kwsWord(native.id));
                    form.setFieldValue(
                      "wakeWordModel",
                      installedWakeWordModels.find((model) => model.provider === provider)?.id ??
                        "",
                    );
                  },
                }}
              >
                {(input) => (
                  <input.SelectInput
                    label="Serviço de palavra de ativação"
                    tooltip="Serviço leve que fica atento no canal apenas para ouvir a palavra que chama o bot, com baixo uso de CPU."
                    id="voice-wake-provider"
                  >
                    <option value="vosk">Vosk local (contínuo)</option>
                    <option value="native_kws">Amostras gravadas localmente (WAV)</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </div>
            <div className="min-w-0">
              <form.Subscribe selector={(state) => state.values.wakeWordProvider}>
                {(provider) => (
                  <form.AppField
                    name="wakeWordModel"
                    listeners={{
                      onChange: ({ value }) => {
                        if (form.getFieldValue("wakeWordProvider") === "native_kws")
                          form.setFieldValue("wakeWord", kwsWord(value));
                      },
                    }}
                  >
                    {(input) => {
                      const current = input.state.value;
                      const available = installedWakeWordModels.filter(
                        (model) =>
                          model.provider ===
                          (provider === "vosk" || provider === "vosk_kws" ? "vosk" : provider),
                      );
                      const hasCurrent = available.some((m) => m.id === current);

                      return (
                        <input.SelectInput
                          label="Modelo de palavra de ativação"
                          tooltip="Modelo ou gravação usada para reconhecer a palavra que acorda o bot. Para usar gravações próprias, importe arquivos WAV na aba Modelos."
                          id="voice-wake-model"
                        >
                          {!hasCurrent && current && (
                            <option value={current}>{current} (não instalado)</option>
                          )}
                          {!current && available.length > 0 && (
                            <option value="">Selecione um modelo</option>
                          )}
                          {!available.length && (
                            <option value="">Instale um modelo ou importe uma amostra WAV</option>
                          )}
                          {available.map((model) => (
                            <option key={model.id} value={model.id}>
                              {model.name}
                            </option>
                          ))}
                        </input.SelectInput>
                      );
                    }}
                  </form.AppField>
                )}
              </form.Subscribe>
            </div>
            <form.Subscribe selector={(state) => state.values.wakeWordProvider}>
              {(provider) => (
                <>
                  <form.AppField name="wakeWord">
                    {(input) => (
                      <input.TextInput
                        id="voice-wake-word"
                        label="Palavra de ativação"
                        tooltip="Palavra ou expressão curta falada antes do comando para chamar o bot no TeamSpeak (ex.: Pentelho)."
                        required
                        readOnly={provider === "native_kws"}
                      />
                    )}
                  </form.AppField>
                </>
              )}
            </form.Subscribe>
            <div className="min-w-0">
              <form.AppField name="activationPolicy">
                {(input) => (
                  <input.SelectInput
                    label="Quando o bot escuta comandos"
                    tooltip="Isolada (padrão): fale primeiro a palavra de ativação e aguarde o bot responder antes do comando, evitando ativações acidentais em conversas. Frase única: permite dizer tudo junto, como 'Pentelho tocar música...'."
                    id="voice-activation-policy"
                  >
                    <option value="isolated">Isolada (padrão seguro)</option>
                    <option value="single_phrase">Frase única (prefixo)</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </div>
            <form.AppField name="wakeWordSensitivity">
              {(input) => (
                <input.NumberInput
                  id="voice-wake-sensitivity"
                  label="Sensibilidade (0 a 1)"
                  tooltip="Valor entre 0 e 1 que controla a facilidade de reconhecer a palavra de ativação. Valores maiores (ex.: 0.75) facilitam o reconhecimento; menores (ex.: 0.40) evitam ativações acidentais."
                  min={0}
                  max={1}
                  step={0.05}
                />
              )}
            </form.AppField>
          </div>
        </section>

        <section className="border-t border-[#2c3749] pt-6" aria-labelledby="command-stt-title">
          <h3
            id="command-stt-title"
            className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400"
          >
            Reconhecimento de fala
          </h3>
          <form.Subscribe selector={(state) => state.values.sttProvider}>
            {(sttProvider) => {
              const isWhisper = sttProvider === "whisper";
              const installedCommandModels = models.filter(
                (m) => m.installed && m.kind === "stt" && m.provider === sttProvider,
              );

              return (
                <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
                  <div className="min-w-0">
                    <form.AppField name="sttProvider">
                      {(input) => (
                        <input.SelectInput
                          label="Serviço local de reconhecimento de fala"
                          tooltip="Vosk: muito leve para comandos em português. Whisper: usado após a palavra de ativação para entender também nomes de músicas e artistas em outros idiomas."
                          id="voice-stt-provider"

                          value={input.state.value}
                          onBlur={input.handleBlur}
                          onChange={(event) => {
                            const nextProvider = event.target.value as "vosk" | "whisper";
                            input.handleChange(nextProvider);

                            const nextModels = models.filter(
                              (m) => m.installed && m.kind === "stt" && m.provider === nextProvider,
                            );
                            const preferred =
                              nextModels.find((m) => m.id === "ggml-base-q5_1.bin") ??
                              nextModels[0];

                            if (preferred) {
                              form.setFieldValue("sttModel", preferred.id);
                            } else if (nextProvider === "whisper") {
                              form.setFieldValue("sttModel", "ggml-base-q5_1.bin");
                            } else {
                              form.setFieldValue("sttModel", "vosk-model-small-pt-0.3");
                            }

                            if (nextProvider === "vosk" && form.state.values.language === "auto") {
                              form.setFieldValue("language", "pt-BR");
                            }
                          }}
                        >
                          <option value="vosk">Vosk Offline</option>
                          <option value="whisper">Whisper Offline (Multilíngue)</option>
                        </input.SelectInput>
                      )}
                    </form.AppField>
                  </div>
                  <div className="min-w-0">
                    <form.AppField name="sttModel">
                      {(input) => {
                        const current = input.state.value;
                        const hasCurrent = installedCommandModels.some((m) => m.id === current);

                        return (
                          <input.SelectInput
                            label="Modelo de reconhecimento de fala"
                            tooltip={
                              isWhisper
                                ? "Modelo multilíngue do Whisper instalado no servidor (recomendado: ggml-base-q5_1.bin). Baixe outros na aba Modelos."
                                : "Selecione um modelo Vosk instalado no servidor. Você pode baixar outros modelos na aba Modelos."
                            }
                            id="voice-stt-model"
                          >
                            {!hasCurrent && current && (
                              <option value={current}>{current} (não instalado)</option>
                            )}
                            {installedCommandModels.length === 0 && !current && (
                              <option value="">Nenhum modelo instalado</option>
                            )}
                            {installedCommandModels.map((model) => (
                              <option key={model.id} value={model.id}>
                                {model.name}
                              </option>
                            ))}
                          </input.SelectInput>
                        );
                      }}
                    </form.AppField>
                  </div>
                  <div className="min-w-0">
                    <form.AppField name="language">
                      {(input) => (
                        <input.SelectInput
                          label="Idioma"
                          tooltip={
                            isWhisper
                              ? "Português (pt-BR) é recomendado para comandos curtos com nomes estrangeiros; Detecção automática identifica o idioma por fala sem traduzir."
                              : "Idioma esperado nas falas do canal (padrão: Português do Brasil pt-BR). Deve corresponder ao modelo Vosk instalado."
                          }
                          id="voice-language"
                        >
                          {isWhisper && <option value="auto">Detecção automática (Whisper)</option>}
                          <option value="pt-BR">Português (Brasil)</option>
                          <option value="en-US">English (US)</option>
                          <option value="es-ES">Español</option>
                        </input.SelectInput>
                      )}
                    </form.AppField>
                  </div>
                  <form.AppField name="wakeWordTimeoutSeconds">
                    {(input) => (
                      <input.NumberInput
                        id="voice-wake-timeout"
                        label="Tempo máximo do comando (s)"
                        tooltip="Janela em segundos (1 a 60) que o bot permanece aguardando e capturando o comando após ouvir a palavra de ativação (ex.: 6s)."
                        min={1}
                        max={60}
                      />
                    )}
                  </form.AppField>
                  {isWhisper ? (
                    <form.AppField name="whisperThreads">
                      {(input) => (
                        <input.NumberInput
                          id="voice-whisper-threads"
                          label="Núcleos de processamento (Whisper)"
                          tooltip="Quantidade de tarefas simultâneas de CPU usadas pelo Whisper (1 a 8). No Raspberry Pi 5, 2 é o valor recomendado para não afetar o áudio do TeamSpeak."
                          min={1}
                          max={8}
                        />
                      )}
                    </form.AppField>
                  ) : (
                    <div className="min-w-0">
                      <form.AppField name="recognitionMode">
                        {(input) => (
                          <input.SelectInput
                            label="Modo de reconhecimento"
                            tooltip="Gramática restrita (padrão): foca apenas nas frases dos comandos de voz ativos e na palavra de ativação, reduzindo erros e uso de CPU. Reconhecimento livre: permite ditar termos abertos, como nomes de músicas em {query}."
                            id="voice-recognition-mode"
                          >
                            <option value="restricted">Gramática restrita (padrão)</option>
                            <option value="free">Reconhecimento livre (Vosk)</option>
                          </input.SelectInput>
                        )}
                      </form.AppField>
                    </div>
                  )}
                  <form.AppField name="unrecognizedResponseTts">
                    {(input) => (
                      <input.TextInput
                        id="voice-unrecognized-response"
                        label="Resposta quando não entender"
                        placeholder="não entendi"
                        tooltip="Frase falada pelo bot no TeamSpeak quando a palavra de ativação é ouvida, mas o comando não corresponde a nenhum comando cadastrado. Padrão: 'não entendi'. Deixe vazio para não falar nada."
                      />
                    )}
                  </form.AppField>
                </div>
              );
            }}
          </form.Subscribe>
        </section>

        <section className="border-t border-[#2c3749] pt-6" aria-labelledby="voice-tts-title">
          <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
            <h3
              id="voice-tts-title"
              className="text-sm font-semibold uppercase tracking-wide text-slate-400"
            >
              Texto para fala
            </h3>
          </div>
          <form.AppField name="ttsEnabled">
            {(input) => (
              <input.SwitchInput
                id="voice-tts-enabled"
                label="Habilitar respostas faladas"
                description="Usado quando um comando de voz possui resposta falada configurada."
                tooltip="Ativa respostas faladas do bot no canal do TeamSpeak quando um comando tem confirmação falada configurada ou usa a ação de falar texto."
              />
            )}
          </form.AppField>
          <div className="mt-4 grid gap-4 sm:grid-cols-3">
            <form.AppField name="maxConcurrentSessions">
              {(input) => (
                <input.NumberInput
                  id="voice-max-sessions"
                  label="Sessões simultâneas"
                  tooltip="Limite máximo de sessões de voz ativas simultaneamente (1 a 32) com isolamento por usuário e origem."
                  min={1}
                  max={32}
                />
              )}
            </form.AppField>
          </div>
          <div className="mt-4">
            <form.AppField name="ttsFallbackEnabled">
              {(input) => (
                <input.SwitchInput
                  id="voice-tts-fallback"
                  label="Usar voz local se o serviço remoto falhar"
                  description="Se a voz escolhida falhar, o bot tenta responder com uma voz instalada no servidor."
                  tooltip="Se o serviço de voz principal falhar, o bot usa uma voz local instalada no servidor (Piper ou eSpeak NG) para não ficar mudo."
                />
              )}
            </form.AppField>
          </div>
          <form.Subscribe selector={(state) => state.values.ttsProvider}>
            {(ttsProvider) => (
              <TtsProviderConfigFields
                form={form}
                ttsProvider={ttsProvider}
                models={models}
                ttsProviders={ttsProviders}
              />
            )}
          </form.Subscribe>
        </section>
      </div>
      <div className="mt-6 flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={save.isPending}>
          {save.isPending ? "Salvando…" : "Salvar configurações"}
        </Button>
        {save.isSuccess && <Alert tone="success">Configurações de voz salvas.</Alert>}
        {save.isError && (
          <Alert tone="error">
            Não foi possível salvar as configurações de voz. Revise os valores e tente novamente.
            <details className="mt-1">
              <summary className="cursor-pointer font-medium">Detalhes técnicos</summary>
              <p className="mt-1 break-words font-mono text-xs">
                {sanitizeTechnicalError(save.error.message)}
              </p>
            </details>
          </Alert>
        )}
      </div>
    </Panel>
  );
}

function TtsProviderConfigFields({
  form,
  ttsProvider,
  models,
  ttsProviders,
}: {
  form: VoiceSettingsFormApi;
  ttsProvider: string;
  models: VoiceModelInfo[];
  ttsProviders: VoiceEngineProviderHealth[];
}) {
  const client = useQueryClient();
  const activeMeta = ttsProviders.find((p) => p.providerId === ttsProvider);
  const isRemote = Boolean(
    activeMeta
      ? activeMeta.capabilities.commercialOptIn || !activeMeta.capabilities.offline
      : ttsProvider in REMOTE_TTS_DEFAULTS,
  );
  const installedTtsModels = models.filter(
    (m) => m.installed && m.kind === "tts" && m.provider === ttsProvider,
  );

  const remoteConfigQuery = useQuery({
    queryKey: ["voice-provider-config", "tts", ttsProvider],
    queryFn: ({ signal }) => voiceTriggerApi.getProviderConfig("tts", ttsProvider, signal),
    enabled: isRemote,
  });

  const providerOptions: VoiceEngineProviderHealth[] =
    ttsProviders.length > 0
      ? ttsProviders
      : [
          {
            providerId: "piper",
            displayName: "Piper Neural TTS (Offline)",
            category: "tts",
            state: "operational",
            latencyMs: null,
            detail: null,
            lastError: null,
            capabilities: {
              offline: true,
              streaming: false,
              supportsCustomModels: true,
              commercialOptIn: false,
              languages: ["pt-BR"],
              sampleRatesHz: [22050],
            },
          },
          {
            providerId: "espeak-ng",
            displayName: "eSpeak NG (Offline Fallback)",
            category: "tts",
            state: "operational",
            latencyMs: null,
            detail: null,
            lastError: null,
            capabilities: {
              offline: true,
              streaming: false,
              supportsCustomModels: false,
              commercialOptIn: false,
              languages: ["pt-BR"],
              sampleRatesHz: [22050],
            },
          },
        ];

  const handleProviderChange = async (nextProvider: string) => {
    const remoteDefaults = REMOTE_TTS_DEFAULTS[nextProvider];
    if (!remoteDefaults) {
      const nextInstalled = models.filter(
        (m) => m.installed && m.kind === "tts" && m.provider === nextProvider,
      );
      const first = nextInstalled[0];
      if (first) {
        form.setFieldValue("ttsModel", first.id);
        form.setFieldValue("ttsVoice", first.id);
      }

      return;
    }

    form.setFieldValue("ttsModel", remoteDefaults.model);
    try {
      const cfg = await client.query({
        queryKey: ["voice-provider-config", "tts", nextProvider],
        queryFn: ({ signal }) => voiceTriggerApi.getProviderConfig("tts", nextProvider, signal),
      });
      form.setFieldValue("ttsVoice", cfg.voiceId?.trim() || remoteDefaults.voice);
    } catch {
      form.setFieldValue("ttsVoice", remoteDefaults.voice);
    }
  };

  return (
    <div className="mt-6 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
      <label className="grid content-start gap-2" htmlFor="voice-tts-provider">
        <form.AppField name="ttsProvider">
          {(input) => (
            <input.SelectInput
              label="Serviço de texto para fala"
              id="voice-tts-provider"
              tooltip="Escolha uma voz local (Piper ou eSpeak NG) ou um serviço remoto ativado em Serviços de voz (ex.: ElevenLabs)."
              value={input.state.value}
              onBlur={input.handleBlur}
              onChange={(event) => {
                const nextProvider = event.target.value;
                input.handleChange(nextProvider);
                void handleProviderChange(nextProvider);
              }}
            >
              {providerOptions.map((provider) => {
                const selectable =
                  isTtsProviderSelectable(provider) || provider.providerId === input.state.value;

                return (
                  <option
                    key={provider.providerId}
                    value={provider.providerId}
                    disabled={!selectable}
                  >
                    {provider.displayName}
                    {!selectable ? " (desativado — configure em Serviços de voz)" : ""}
                  </option>
                );
              })}
            </input.SelectInput>
          )}
        </form.AppField>
      </label>

      {isRemote ? (
        <RemoteTtsModelAndVoiceFields
          form={form}
          ttsProvider={ttsProvider}
          configuredVoiceId={remoteConfigQuery.data?.voiceId}
        />
      ) : (
        <LocalTtsModelAndVoiceFields
          form={form}
          ttsProvider={ttsProvider}
          installedTtsModels={installedTtsModels}
        />
      )}

      <form.AppField name="ttsSpeed">
        {(input) => (
          <input.NumberInput
            id="voice-tts-speed"
            label="Velocidade"
            tooltip="Multiplicador de velocidade da fala entre 0.25 e 4.0. O valor 1.0 corresponde à velocidade normal."
            min={0.25}
            max={4}
            step={0.05}
          />
        )}
      </form.AppField>
      <form.AppField name="ttsVolume">
        {(input) => (
          <input.NumberInput
            id="voice-tts-volume"
            label="Volume (%)"
            tooltip="Volume da voz falada pelo bot no TeamSpeak, de 0% (mudo) a 100%."
            min={0}
            max={100}
          />
        )}
      </form.AppField>
    </div>
  );
}

function LocalTtsModelAndVoiceFields({
  form,
  ttsProvider,
  installedTtsModels,
}: {
  form: VoiceSettingsFormApi;
  ttsProvider: string;
  installedTtsModels: VoiceModelInfo[];
}) {
  return (
    <>
      <label className="grid content-start gap-2" htmlFor="voice-tts-model">
        <form.AppField name="ttsModel">
          {(input) => {
            const current = input.state.value;
            const hasCurrent = installedTtsModels.some((m) => m.id === current);

            return (
              <input.SelectInput
                label="Modelo de voz sintetizada"
                tooltip="Modelos instalados no servidor para o serviço local selecionado."
                id="voice-tts-model"
                value={current}
                onBlur={input.handleBlur}
                onChange={(event) => {
                  const nextModel = event.target.value;
                  input.handleChange(nextModel);
                  if (ttsProvider === "piper") {
                    form.setFieldValue("ttsVoice", nextModel);
                  }
                }}
              >
                {!hasCurrent && current && (
                  <option value={current}>{current} (não instalado)</option>
                )}
                {installedTtsModels.length === 0 && !current && (
                  <option value="">Nenhum modelo instalado</option>
                )}
                {installedTtsModels.map((model) => (
                  <option key={model.id} value={model.id}>
                    {model.name}
                  </option>
                ))}
              </input.SelectInput>
            );
          }}
        </form.AppField>
      </label>
      <label className="grid content-start gap-2" htmlFor="voice-tts-voice">
        <form.AppField name="ttsVoice">
          {(input) => {
            const current = input.state.value;
            const hasCurrent = installedTtsModels.some((m) => m.id === current);

            return (
              <input.SelectInput
                id="voice-tts-voice"
                label="Voz"
                tooltip="Voz instalada usada quando o bot fala no canal (no Piper corresponde ao arquivo .onnx; no eSpeak NG seleciona o idioma/voz)."
              >
                {!hasCurrent && current && (
                  <option value={current}>{current} (não instalado)</option>
                )}
                {installedTtsModels.length === 0 && !current && (
                  <option value="">Nenhuma voz instalada</option>
                )}
                {installedTtsModels.map((model) => (
                  <option key={model.id} value={model.id}>
                    {model.name}
                  </option>
                ))}
              </input.SelectInput>
            );
          }}
        </form.AppField>
      </label>
    </>
  );
}

function RemoteTtsModelAndVoiceFields({
  form,
  ttsProvider,
  configuredVoiceId,
}: {
  form: VoiceSettingsFormApi;
  ttsProvider: string;
  configuredVoiceId?: string | null;
}) {
  const defaults = REMOTE_TTS_DEFAULTS[ttsProvider] ?? {
    model: "default",
    voice: "default",
    voiceHint: "Identificador de voz utilizado pelo serviço remoto.",
  };

  return (
    <>
      {ttsProvider === "elevenlabs" ? (
        <label className="grid content-start gap-2" htmlFor="voice-tts-model">
          <form.AppField name="ttsModel">
            {(input) => {
              const current = input.state.value;
              const hasCurrent = ELEVENLABS_MODELS.some((m) => m.id === current);

              return (
                <input.SelectInput
                  id="voice-tts-model"
                  label="Modelo ElevenLabs"
                  tooltip="Modelo remoto do ElevenLabs (eleven_flash_v2_5 oferece menor latência para respostas em tempo real)."
                >
                  {!hasCurrent && current && <option value={current}>{current}</option>}
                  {ELEVENLABS_MODELS.map((model) => (
                    <option key={model.id} value={model.id}>
                      {model.name}
                    </option>
                  ))}
                </input.SelectInput>
              );
            }}
          </form.AppField>
        </label>
      ) : (
        <form.AppField name="ttsModel">
          {(input) => (
            <input.TextInput
              id="voice-tts-model"
              label="Modelo remoto"
              tooltip="Identificador do modelo enviado ao serviço remoto de texto para fala."
              placeholder={defaults.model}
              required
            />
          )}
        </form.AppField>
      )}

      <div className="grid content-start gap-1.5">
        <form.AppField name="ttsVoice">
          {(input) => (
            <input.TextInput
              id="voice-tts-voice"
              label="Identificador da voz"
              tooltip={defaults.voiceHint}
              placeholder={configuredVoiceId || defaults.voice}
              required
            />
          )}
        </form.AppField>
        {configuredVoiceId && (
          <button
            type="button"
            className="justify-self-start text-xs text-indigo-300 hover:underline"
            onClick={() => form.setFieldValue("ttsVoice", configuredVoiceId)}
          >
            Usar Voice ID salvo ({configuredVoiceId})
          </button>
        )}
      </div>
    </>
  );
}
