import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { voiceSettingsSchema } from "../../features/voice-triggers/schema";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { cx } from "../../lib/class-names";
import type { VoiceSettings as Settings } from "../../types/voiceTriggers";
import { FieldHelp } from "../Tooltip";
import { Alert, Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

export function VoiceSettings() {
  const { data, error } = useApi<Settings>("/voice-triggers/settings");

  if (error && !data)
    return <Alert>Não foi possível carregar as configurações de voz: {error.message}</Alert>;
  if (!data)
    return (
      <Panel>
        <p className="text-sm text-slate-400">Carregando configurações de voz…</p>
      </Panel>
    );

  return <VoiceSettingsForm initial={data} />;
}

function VoiceSettingsForm({ initial }: { initial: Settings }) {
  const client = useQueryClient();
  const defaults = useRef(initial).current;
  const save = useMutation({
    mutationFn: voiceTriggerApi.saveSettings,
    onSuccess: (settings) => {
      client.setQueryData(["/voice-triggers/settings"], settings);
      void client.invalidateQueries({ queryKey: ["/voice-triggers/status"], exact: true });
      void client.invalidateQueries({ queryKey: ["/voice-triggers/providers"], exact: true });
    },
  });
  const form = useAppForm({
    defaultValues: defaults,
    validators: { onSubmit: voiceSettingsSchema },
    onSubmit: async ({ value }) => {
      try {
        await save.mutateAsync(value);
      } catch {
        /* O erro da mutação é exibido abaixo. */
      }
    },
  });

  return (
    <Panel
      as="form"
      aria-labelledby="voice-settings-title"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <SectionHeading
        id="voice-settings-title"
        title="Configurações de voz"
        description="O processamento acontece no serviço do bot; esta página nunca solicita acesso ao microfone."
      />
      <div className="grid gap-6">
        <section aria-labelledby="voice-recognition-title">
          <h3
            id="voice-recognition-title"
            className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400"
          >
            Reconhecimento de voz
          </h3>
          <form.AppField name="enabled">
            {(input) => (
              <input.SwitchInput
                id="voice-enabled"
                label="Habilitar reconhecimento globalmente"
                description="Permite que o bot processe comandos mesmo com esta página fechada."
                tooltip="Ativa ou pausa o reconhecimento de voz no servidor. Começa desativado por padrão por privacidade; o bot só processa áudio no TeamSpeak quando ligado."
              />
            )}
          </form.AppField>
          <div className="mt-4 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <label className="grid gap-2" htmlFor="voice-language">
              <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                Idioma
                <FieldHelp
                  label="Idioma"
                  text="Idioma esperado nas falas do canal (padrão: Português do Brasil pt-BR). Deve corresponder ao modelo Vosk instalado."
                />
              </span>
              <form.AppField name="language">
                {(input) => (
                  <input.SelectInput id="voice-language" className={field}>
                    <option value="pt-BR">Português (Brasil)</option>
                    <option value="en-US">English (US)</option>
                    <option value="es-ES">Español</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </label>
            <label className="grid gap-2" htmlFor="voice-recognition-mode">
              <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                Modo de reconhecimento
                <FieldHelp
                  label="Modo de reconhecimento"
                  text="Gramática restrita (padrão): limita o Vosk às frases dos triggers ativos e à wake word, reduzindo falsos positivos e CPU. Reconhecimento livre: permite ditar termos abertos como nomes de músicas em {query}."
                />
              </span>
              <form.AppField name="recognitionMode">
                {(input) => (
                  <input.SelectInput id="voice-recognition-mode" className={field}>
                    <option value="restricted">Gramática restrita (padrão)</option>
                    <option value="free">Reconhecimento livre (Vosk)</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </label>
            <label className="grid gap-2" htmlFor="voice-stt-provider">
              <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                Provider STT (Offline)
                <FieldHelp
                  label="Provider STT"
                  text="Motor offline de Speech-to-Text usado pelo bot. Apenas o Vosk local é suportado — nenhum áudio é enviado para nuvem ou LLMs."
                />
              </span>
              <form.AppField name="sttProvider">
                {(input) => (
                  <input.SelectInput id="voice-stt-provider" className={field}>
                    <option value="vosk">Vosk Offline</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </label>
            <form.AppField name="sttModel">
              {(input) => (
                <input.TextInput
                  id="voice-stt-model"
                  label="Modelo STT"
                  tooltip="Nome da pasta do modelo Vosk offline no servidor. Padrão recomendado em português: vosk-model-small-pt-0.3."
                  required
                />
              )}
            </form.AppField>
          </div>
        </section>

        <section className="border-t border-[#2c3749] pt-6" aria-labelledby="wake-word-title">
          <h3
            id="wake-word-title"
            className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400"
          >
            Wake Word e Speech-to-Text
          </h3>
          <div className="grid gap-4 sm:grid-cols-3">
            <form.AppField name="wakeWord">
              {(input) => (
                <input.TextInput
                  id="voice-wake-word"
                  label="Palavra de ativação"
                  tooltip="Palavra ou expressão curta falada antes do comando para acordar o bot (ex.: Pentelho). Usada nos triggers que exigem wake word."
                  required
                />
              )}
            </form.AppField>
            <form.AppField name="wakeWordSensitivity">
              {(input) => (
                <input.NumberInput
                  id="voice-wake-sensitivity"
                  label="Sensibilidade (0 a 1)"
                  tooltip="Valor entre 0 e 1 que controla a facilidade de detectar a wake word. Valores maiores (ex.: 0.75) facilitam a detecção; menores (ex.: 0.4) evitam ativações acidentais."
                  min={0}
                  max={1}
                  step={0.05}
                />
              )}
            </form.AppField>
            <form.AppField name="wakeWordTimeoutSeconds">
              {(input) => (
                <input.NumberInput
                  id="voice-wake-timeout"
                  label="Tempo para o comando (s)"
                  tooltip="Janela em segundos (1 a 60) que o bot permanece aguardando o comando após ouvir a palavra de ativação (ex.: 6s)."
                  min={1}
                  max={60}
                />
              )}
            </form.AppField>
          </div>
        </section>

        <section className="border-t border-[#2c3749] pt-6" aria-labelledby="voice-tts-title">
          <h3
            id="voice-tts-title"
            className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400"
          >
            Text-to-Speech
          </h3>
          <form.AppField name="ttsEnabled">
            {(input) => (
              <input.SwitchInput
                id="voice-tts-enabled"
                label="Habilitar respostas faladas"
                description="Usado somente quando o trigger possui uma resposta TTS."
                tooltip="Ativa respostas faladas locais no TeamSpeak quando um trigger tem o campo 'Resposta TTS opcional' preenchido ou executa a ação tts.speak."
              />
            )}
          </form.AppField>
          <div className="mt-4 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            <label className="grid gap-2" htmlFor="voice-tts-provider">
              <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                Provider TTS (Local)
                <FieldHelp
                  label="Provider TTS"
                  text="Sintetizador de voz local e offline: Piper TTS (voz neural natural, recomendada para ARM64/Raspberry Pi 5) ou eSpeak NG (ultra leve)."
                />
              </span>
              <form.AppField name="ttsProvider">
                {(input) => (
                  <input.SelectInput id="voice-tts-provider" className={field}>
                    <option value="piper">Piper TTS (Local Offline)</option>
                    <option value="espeak-ng">eSpeak NG (Local Offline)</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </label>
            <form.AppField name="ttsModel">
              {(input) => (
                <input.TextInput
                  id="voice-tts-model"
                  label="Modelo TTS"
                  tooltip="Identificador ou caminho do modelo de voz local (ex.: pt_BR-faber-medium para Piper)."
                  required
                />
              )}
            </form.AppField>
            <form.AppField name="ttsVoice">
              {(input) => (
                <input.TextInput
                  id="voice-tts-voice"
                  label="Voz"
                  tooltip="Nome da voz usada na síntese local (ex.: pt_BR-faber-medium no Piper ou pt-br no eSpeak NG)."
                  required
                />
              )}
            </form.AppField>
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
                  tooltip="Volume das respostas faladas de TTS no TeamSpeak, de 0% (mudo) a 100%."
                  min={0}
                  max={100}
                />
              )}
            </form.AppField>
          </div>
        </section>
      </div>
      <div className="mt-6 flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={save.isPending}>
          {save.isPending ? "Salvando…" : "Salvar configurações"}
        </Button>
        {save.isSuccess && <Alert tone="success">Configurações de voz salvas.</Alert>}
        {save.isError && <Alert>{save.error.message}</Alert>}
      </div>
    </Panel>
  );
}
