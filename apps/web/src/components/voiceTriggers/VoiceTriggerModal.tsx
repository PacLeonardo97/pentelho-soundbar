import type { Sound } from "@soundbot/shared";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import {
  emptyVoiceTrigger,
  voiceActions,
  voiceTriggerInput,
  voiceTriggerToForm,
} from "../../features/voice-triggers/model";
import { voiceTriggerSchema } from "../../features/voice-triggers/schema";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { cx } from "../../lib/class-names";
import type { ActionTemplateSpec, VoiceTrigger } from "../../types/voiceTriggers";
import { Modal } from "../Modal";
import { FieldHelp } from "../Tooltip";
import { Alert, Button } from "../ui";
import { field, labelText } from "../ui-styles";
import { ResponseTtsEditor } from "./ResponseTtsEditor";

type Channel = { id: string; name: string };

export function VoiceTriggerModal({
  trigger,
  onClose,
}: {
  trigger: VoiceTrigger | null;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const { data: sounds = [] } = useApi<Sound[]>("/sounds");
  const { data: channels = [] } = useApi<Channel[]>("/teamspeak/channels");
  const { data: templateSpecs = [] } = useApi<ActionTemplateSpec[]>("/voice-triggers/templates");
  const defaults = useRef(trigger ? voiceTriggerToForm(trigger) : emptyVoiceTrigger).current;
  const save = useMutation({
    mutationFn: (input: ReturnType<typeof voiceTriggerInput>) =>
      trigger ? voiceTriggerApi.update(trigger.id, input) : voiceTriggerApi.create(input),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ["/voice-triggers"], exact: true });
      onClose();
    },
  });
  const form = useAppForm({
    defaultValues: defaults,
    validators: { onSubmit: voiceTriggerSchema },
    onSubmit: async ({ value }) => {
      try {
        await save.mutateAsync(voiceTriggerInput(value));
      } catch {
        /* O erro da mutação é exibido abaixo. */
      }
    },
  });

  return (
    <Modal
      title={trigger ? `Editar ${trigger.name}` : "Novo Voice Trigger"}
      description="Configure o reconhecimento e a ação que o bot deverá executar no TeamSpeak."
      onClose={onClose}
      closeDisabled={save.isPending}
      className="max-w-4xl"
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void form.handleSubmit();
        }}
      >
        <div className="grid gap-4 sm:grid-cols-2">
          <form.AppField name="name">
            {(input) => (
              <input.TextInput
                id="voice-trigger-name"
                label="Nome"
                tooltip="Nome curto para identificar este trigger na lista e no histórico (ex.: Tocar música, Buzina)."
                required
                placeholder="Ex.: Play Music"
              />
            )}
          </form.AppField>
          <label className="grid gap-2" htmlFor="voice-trigger-match">
            <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
              Tipo de correspondência
              <FieldHelp
                label="Tipo de correspondência"
                text="Frase exata: a fala deve ser idêntica. Contém a frase: dispara se a frase aparecer em qualquer parte da fala. Padrão com parâmetros: captura variáveis como {query} ou {volume}."
                align="end"
              />
            </span>
            <form.AppField name="matchType">
              {(input) => (
                <input.SelectInput id="voice-trigger-match" className={field}>
                  <option value="exact">Frase exata</option>
                  <option value="contains">Contém a frase</option>
                  <option value="pattern">Padrão com parâmetros</option>
                </input.SelectInput>
              )}
            </form.AppField>
          </label>
        </div>
        <div className="mt-4">
          <form.AppField name="description">
            {(input) => (
              <input.TextInput
                id="voice-trigger-description"
                label="Descrição opcional"
                tooltip="Resumo opcional explicando o que este comando faz para facilitar a organização."
                placeholder="Para que este comando serve?"
              />
            )}
          </form.AppField>
        </div>
        <div className="mt-4 grid gap-4 sm:grid-cols-2">
          <form.AppField name="phrasesText">
            {(input) => (
              <input.TextArea
                id="voice-trigger-phrases"
                label="Frases de reconhecimento"
                tooltip="Escreva uma frase ou variação por linha (ex.: 'toca a música {query}' ou 'pausa a música'). Acentos e maiúsculas são normalizados automaticamente."
                helperText={"Uma por linha. Em padrões, use parâmetros como {query}."}
                rows={4}
                required
                placeholder={"toca a música {query}\npesquisa {query}"}
              />
            )}
          </form.AppField>
          <form.AppField name="permissionsText">
            {(input) => (
              <input.TextArea
                id="voice-trigger-permissions"
                label="Permissões de execução"
                tooltip="Informe um grupo ou papel permitido por linha (ex.: admin, moderador). Deixe em branco ou escreva 'todos' para permitir qualquer usuário."
                helperText="Grupos ou identificadores permitidos, um por linha. Deixe vazio para todos."
                rows={4}
                placeholder={"admin\nmoderador"}
              />
            )}
          </form.AppField>
        </div>

        <div className="mt-6 rounded-xl border border-[#2c3749] bg-[#111a29] p-4">
          <h3 className="mb-4 text-sm font-semibold uppercase tracking-wide text-slate-400">
            Ação e parâmetros
          </h3>
          <label className="grid gap-2" htmlFor="voice-trigger-action">
            <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
              Ação executada
              <FieldHelp
                label="Ação executada"
                text="Ação do bot que será executada quando a frase for reconhecida (tocar som, música, vídeo, ajustar volume, mover o bot ou falar via TTS)."
              />
            </span>
            <form.AppField name="action">
              {(input) => (
                <input.SelectInput id="voice-trigger-action" className={field}>
                  {voiceActions.map((action) => (
                    <option key={action.value} value={action.value}>
                      {action.label}
                    </option>
                  ))}
                </input.SelectInput>
              )}
            </form.AppField>
          </label>
          <div className="mt-4">
            <form.Subscribe selector={(state) => state.values.action}>
              {(action) => {
                const definition = voiceActions.find((item) => item.value === action);
                if (definition?.parameter === "soundId")
                  return (
                    <label className="grid gap-2" htmlFor="voice-trigger-sound">
                      <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                        Som cadastrado
                        <FieldHelp
                          label="Som cadastrado"
                          text="Escolha qual efeito do Soundboard será reproduzido no canal quando o trigger disparar."
                        />
                      </span>
                      <form.AppField name="soundId">
                        {(input) => (
                          <input.SelectInput id="voice-trigger-sound" className={field} required>
                            <option value="">Selecione um som</option>
                            {sounds.map((sound) => (
                              <option key={sound.id} value={sound.id}>
                                {sound.name}
                              </option>
                            ))}
                          </input.SelectInput>
                        )}
                      </form.AppField>
                    </label>
                  );
                if (definition?.parameter === "query")
                  return (
                    <form.AppField name="query">
                      {(input) => (
                        <input.TextInput
                          id="voice-trigger-query"
                          label={
                            action === "video.play"
                              ? "Vídeo, URL ou parâmetro de busca"
                              : "Busca ou parâmetro dinâmico"
                          }
                          tooltip="Texto fixo para buscar (ex.: lofi hip hop) ou o placeholder {query} para reutilizar o que foi falado na frase de reconhecimento."
                          helperText="Use {query} para receber o valor extraído da frase."
                          required
                          placeholder="{query}"
                        />
                      )}
                    </form.AppField>
                  );
                if (definition?.parameter === "volume")
                  return (
                    <form.AppField name="volume">
                      {(input) => (
                        <input.NumberInput
                          id="voice-trigger-volume"
                          label="Volume (%)"
                          tooltip="Volume alvo do soundboard/player (0 a 100%). Se a frase usar {volume}, o número falado substitui este valor."
                          min={0}
                          max={100}
                        />
                      )}
                    </form.AppField>
                  );
                if (definition?.parameter === "channelId")
                  return (
                    <label className="grid gap-2" htmlFor="voice-trigger-channel">
                      <span className={cx(labelText, "inline-flex items-center gap-1.5")}>
                        Canal de destino
                        <FieldHelp
                          label="Canal de destino"
                          text="Canal do TeamSpeak para onde o bot será movido ao reconhecer o comando."
                        />
                      </span>
                      <form.AppField name="channelId">
                        {(input) => (
                          <input.SelectInput id="voice-trigger-channel" className={field} required>
                            <option value="">Selecione um canal</option>
                            {channels.map((channel) => (
                              <option key={channel.id} value={channel.id}>
                                {channel.name}
                              </option>
                            ))}
                          </input.SelectInput>
                        )}
                      </form.AppField>
                    </label>
                  );
                if (definition?.parameter === "text")
                  return (
                    <form.AppField name="text">
                      {(input) => (
                        <input.TextArea
                          id="voice-trigger-text"
                          label="Texto a ser falado"
                          tooltip="Mensagem que o bot falará via TTS local. Você pode interpolar placeholders capturados da frase, como {query}."
                          helperText="Parâmetros capturados, como {query}, podem ser reutilizados."
                          rows={3}
                          required
                        />
                      )}
                    </form.AppField>
                  );

                return <p className="text-sm text-slate-400">Esta ação não exige parâmetros.</p>;
              }}
            </form.Subscribe>
          </div>
        </div>

        <div className="mt-5 grid gap-4 sm:grid-cols-3">
          <form.AppField name="priority">
            {(input) => (
              <input.NumberInput
                id="voice-trigger-priority"
                label="Prioridade"
                tooltip="Número de 0 a 10000 usado para desempatar quando mais de um trigger corresponde à mesma fala. Valores maiores têm preferência."
                min={0}
                max={10000}
              />
            )}
          </form.AppField>
          <form.AppField name="cooldownSeconds">
            {(input) => (
              <input.NumberInput
                id="voice-trigger-cooldown"
                label="Cooldown (segundos)"
                tooltip="Tempo mínimo em segundos (0 a 86400) antes que este mesmo trigger possa ser disparado novamente."
                min={0}
                max={86400}
              />
            )}
          </form.AppField>
          <form.AppField name="minConfidence">
            {(input) => (
              <input.NumberInput
                id="voice-trigger-confidence"
                label="Confiança mínima (0 a 1)"
                tooltip="Pontuação mínima do Vosk (0 a 1) exigida para aceitar o comando. Recomendado: 0.70 a 0.80 para evitar disparos por ruído."
                min={0}
                max={1}
                step={0.05}
              />
            )}
          </form.AppField>
        </div>
        <form.Subscribe selector={(state) => state.values.action}>
          {(action) => (
            <form.AppField name="responseTts">
              {(input) => (
                <ResponseTtsEditor
                  action={action}
                  value={input.state.value}
                  onChange={input.handleChange}
                  onBlur={input.handleBlur}
                  specs={templateSpecs}
                />
              )}
            </form.AppField>
          )}
        </form.Subscribe>
        <div className="mt-5 divide-y divide-[#2c3749]">
          <form.AppField name="requireWakeWord">
            {(input) => (
              <input.SwitchInput
                id="voice-trigger-wake-required"
                label="Exigir palavra de ativação"
                description="A frase só será considerada depois da wake word global."
                tooltip="Quando ligado, o comando só funciona após o usuário falar a wake word global configurada (ex.: 'Pentelho, ...')."
                containerClassName="py-3"
              />
            )}
          </form.AppField>
          <form.AppField name="enabled">
            {(input) => (
              <input.SwitchInput
                id="voice-trigger-enabled"
                label="Trigger habilitado"
                description="Triggers desativados continuam salvos, mas não são reconhecidos."
                tooltip="Controla se o trigger participa do reconhecimento e da gramática restrita do Vosk."
                containerClassName="py-3"
              />
            )}
          </form.AppField>
        </div>
        <form.Subscribe selector={(state) => state.errors.length > 0}>
          {(hasErrors) =>
            hasErrors && (
              <div className="mt-4">
                <Alert>Revise os campos obrigatórios e os valores informados.</Alert>
              </div>
            )
          }
        </form.Subscribe>
        {save.isError && (
          <div className="mt-4">
            <Alert>{save.error.message}</Alert>
          </div>
        )}
        <div className="mt-6 flex flex-wrap justify-end gap-2">
          <Button variant="subtle" disabled={save.isPending} onClick={onClose}>
            Cancelar
          </Button>
          <Button type="submit" disabled={save.isPending}>
            {save.isPending ? "Salvando…" : trigger ? "Salvar alterações" : "Criar trigger"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
