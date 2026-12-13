import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ShieldAlert } from "lucide-react";
import { useRef } from "react";

import { voiceTriggerApi } from "../../features/voice-triggers/api";
import {
  remoteProviderPayload,
  remoteProviderSchema,
  type RemoteProviderValues,
} from "../../features/voice-triggers/provider-config";
import { useAppForm } from "../../forms/form";
import type { VoiceEngineProviderHealth, VoiceProviderConfig } from "../../types/voiceTriggers";
import { Button } from "../ui";
import type { ProviderGuide } from "./ProviderConfigModal";
import { VoiceDiagnosticAlert } from "./VoiceDiagnosticAlert";

type Props = {
  provider: VoiceEngineProviderHealth;
  guide: ProviderGuide;
  initial: VoiceProviderConfig;
  onClose: () => void;
};

export function RemoteProviderForm({ provider, guide, initial, onClose }: Props) {
  const client = useQueryClient();
  const isPolly = provider.providerId === "amazon_polly";
  const defaults = useRef<RemoteProviderValues>({
    enabled: initial.enabled,
    endpointUrl: initial.endpointUrl,
    apiKey: "",
    clearApiKey: false,
    region: initial.region ?? "",
    voiceId: initial.voiceId ?? "",
    timeoutMs: Math.min(initial.timeoutMs || 8000, 30000),
    awsAccessKeyId: "",
    awsSecretAccessKey: "",
    awsSessionToken: "",
  }).current;
  const save = useMutation({
    mutationFn: (value: RemoteProviderValues) =>
      voiceTriggerApi.saveProviderConfig(
        provider.category,
        provider.providerId,
        remoteProviderPayload(value, isPolly),
      ),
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
  const form = useAppForm({
    defaultValues: defaults,
    validators: { onSubmit: remoteProviderSchema },
    onSubmit: async ({ value }) => {
      try {
        await save.mutateAsync(value);
      } catch {
        /* A mutação mantém o diagnóstico e os campos. */
      }
    },
  });

  return (
    <form
      className="mt-4 grid gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
    >
      <form.AppField name="enabled">
        {(field) => <field.SwitchInput id="provider-enabled-toggle" label="Ativar este provider" />}
      </form.AppField>
      <p className="text-xs text-slate-400">
        Providers comerciais/remotos começam desativados por padrão.
      </p>
      <form.AppField name="endpointUrl">
        {(field) => (
          <field.TextInput
            id="provider-endpoint-url"
            label="Endpoint URL (HTTPS obrigatório)"
            type="url"
            placeholder="https://..."
          />
        )}
      </form.AppField>
      {isPolly ? (
        <>
          <form.AppField name="awsAccessKeyId">
            {(field) => (
              <field.TextInput
                id="provider-aws-access-key"
                label="AWS Access Key ID"
                type="password"
                autoComplete="off"
              />
            )}
          </form.AppField>
          <form.AppField name="awsSecretAccessKey">
            {(field) => (
              <field.TextInput
                id="provider-aws-secret-key"
                label="AWS Secret Access Key"
                type="password"
                autoComplete="new-password"
              />
            )}
          </form.AppField>
          <form.AppField name="awsSessionToken">
            {(field) => (
              <field.TextInput
                id="provider-aws-session-token"
                label="AWS Session Token (opcional)"
                type="password"
                autoComplete="off"
              />
            )}
          </form.AppField>
        </>
      ) : (
        <form.AppField name="apiKey">
          {(field) => (
            <field.TextInput
              id="provider-api-key"
              label={guide.apiKeyLabel ?? "API Key / Credencial"}
              type="password"
              autoComplete="off"
              placeholder={
                initial.hasApiKey
                  ? "Deixe vazio para manter a credencial salva"
                  : "Cole sua chave secreta aqui"
              }
            />
          )}
        </form.AppField>
      )}
      {initial.hasApiKey && (
        <>
          <p className="text-xs text-slate-400">
            Credencial salva. Deixe os campos secretos vazios para mantê-la.
          </p>
          <form.AppField name="clearApiKey">
            {(field) => (
              <field.SwitchInput id="provider-clear-credential" label="Remover credencial salva" />
            )}
          </form.AppField>
        </>
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        {guide.needsRegion && (
          <form.AppField name="region">
            {(field) => (
              <field.TextInput
                id="provider-region"
                label="Região"
                placeholder={guide.regionPlaceholder}
              />
            )}
          </form.AppField>
        )}
        <form.AppField name="voiceId">
          {(field) => (
            <field.TextInput
              id="provider-voice-id"
              label="Voice ID / Nome da Voz"
              placeholder={guide.voicePlaceholder}
            />
          )}
        </form.AppField>
        <form.AppField name="timeoutMs">
          {(field) => (
            <field.NumberInput
              id="provider-timeout"
              label="Timeout (ms)"
              min={1000}
              max={30000}
              step={500}
            />
          )}
        </form.AppField>
      </div>
      <p className="flex items-center gap-1.5 text-xs text-amber-300">
        <ShieldAlert size={14} className="shrink-0" />
        Endereços locais/internos são bloqueados automaticamente contra SSRF.
      </p>
      <form.Subscribe selector={(state) => state.errors}>
        {(errors) =>
          errors.length > 0 && (
            <p role="alert" className="text-sm text-rose-300">
              Confira os campos e informe um endpoint HTTPS e credenciais completas.
            </p>
          )
        }
      </form.Subscribe>
      {save.isError && <VoiceDiagnosticAlert error={save.error} />}
      <div className="mt-1 flex justify-end gap-2">
        <Button type="button" variant="subtle" onClick={onClose}>
          Cancelar
        </Button>
        <form.Subscribe selector={(state) => state.isSubmitting}>
          {(isSubmitting) => (
            <Button type="submit" disabled={isSubmitting}>
              {isSubmitting ? "Salvando…" : "Salvar configuração"}
            </Button>
          )}
        </form.Subscribe>
      </div>
    </form>
  );
}
