import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import { voiceSettingsSchema } from "../../features/voice-triggers/schema";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import type { VoiceSettings as Settings } from "../../types/voiceTriggers";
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
              />
            )}
          </form.AppField>
          <div className="mt-4 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <label className="grid gap-2" htmlFor="voice-language">
              <span className={labelText}>Idioma</span>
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
              <span className={labelText}>Modo de reconhecimento</span>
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
              <span className={labelText}>Provider STT (Offline)</span>
              <form.AppField name="sttProvider">
                {(input) => (
                  <input.SelectInput id="voice-stt-provider" className={field}>
                    <option value="vosk">Vosk Offline</option>
                  </input.SelectInput>
                )}
              </form.AppField>
            </label>
            <form.AppField name="sttModel">
              {(input) => <input.TextInput id="voice-stt-model" label="Modelo STT" required />}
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
                <input.TextInput id="voice-wake-word" label="Palavra de ativação" required />
              )}
            </form.AppField>
            <form.AppField name="wakeWordSensitivity">
              {(input) => (
                <input.NumberInput
                  id="voice-wake-sensitivity"
                  label="Sensibilidade (0 a 1)"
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
              />
            )}
          </form.AppField>
          <div className="mt-4 grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            <label className="grid gap-2" htmlFor="voice-tts-provider">
              <span className={labelText}>Provider TTS (Local)</span>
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
              {(input) => <input.TextInput id="voice-tts-model" label="Modelo TTS" required />}
            </form.AppField>
            <form.AppField name="ttsVoice">
              {(input) => <input.TextInput id="voice-tts-voice" label="Voz" required />}
            </form.AppField>
            <form.AppField name="ttsSpeed">
              {(input) => (
                <input.NumberInput
                  id="voice-tts-speed"
                  label="Velocidade"
                  min={0.25}
                  max={4}
                  step={0.05}
                />
              )}
            </form.AppField>
            <form.AppField name="ttsVolume">
              {(input) => (
                <input.NumberInput id="voice-tts-volume" label="Volume (%)" min={0} max={100} />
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
