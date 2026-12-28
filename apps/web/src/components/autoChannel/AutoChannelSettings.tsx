import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { api } from "../../lib/api";
import { sanitizeTechnicalError } from "../../lib/error-display";
import type { AutoChannelSettings as S } from "../../types/autoChannel";
import { Alert, Button, Panel, SectionHeading, Switch } from "../ui";

const list = (s: string) =>
  s
    .split(/[\n,]/)
    .map((x) => x.trim())
    .filter(Boolean);

export function AutoChannelSettings() {
  const { data } = useApi<S>("/auto-channel/settings");

  return data ? <AutoChannelForm initial={data} /> : null;
}

function AutoChannelForm({ initial }: { initial: S }) {
  const qc = useQueryClient();
  const defaults = useRef({
    ...initial,
    channels: initial.ignoredChannels.join("\n"),
    uids: initial.ignoredUids.join("\n"),
  }).current;
  const form = useAppForm({
    defaultValues: defaults,
    validators: {
      onSubmit: z.object({
        enabled: z.boolean(),
        disconnectWhenEmpty: z.boolean(),
        resumePlaybackOnReconnect: z.boolean(),
        selectionStrategy: z.enum(["most_users", "first_available"]),
        idleTimeoutSeconds: z.number().min(10),
        joinDelaySeconds: z.number().min(0),
        pollIntervalSeconds: z.number().min(1),
        ignoredChannels: z.array(z.string()),
        ignoredUids: z.array(z.string()),
        channels: z.string(),
        uids: z.string(),
      }),
    },
    onSubmit: async ({ value }) => {
      const { channels, uids, ...settings } = value;
      try {
        await save.mutateAsync({
          ...settings,
          ignoredChannels: list(channels),
          ignoredUids: list(uids),
        });
      } catch {
        /* Error is rendered below. */
      }
    },
  });
  const save = useMutation({
    mutationFn: (body: S) => api<S>("/auto-channel/settings", "PATCH", body),
    onSuccess: (s) => {
      qc.setQueryData(["/auto-channel/settings"], s);
      void qc.invalidateQueries({ queryKey: ["/auto-channel/status"] });
    },
  });

  return (
    <Panel
      as="form"
      onSubmit={(event) => {
        event.preventDefault();
        void form.handleSubmit();
      }}
      className="mt-4"
    >
      <SectionHeading
        title="Gerenciamento automático de canais"
        description="Move o bot para canais ocupados e desconecta quando o servidor fica vazio. As mudanças valem na hora."
      />
      <div className="divide-y divide-[#2c3749]">
        <form.AppField name="enabled">
          {(input) => (
            <input.SwitchInput
              id="auto-enabled"
              label="Ativar gerenciamento automático"
              containerClassName="py-2"
            />
          )}
        </form.AppField>
        <form.AppField name="disconnectWhenEmpty">
          {(input) => (
            <input.SwitchInput
              id="auto-disconnect"
              label="Desconectar quando o servidor estiver vazio"
              containerClassName="py-2"
            />
          )}
        </form.AppField>
        <form.Field name="selectionStrategy">
          {(input) => (
            <Switch
              id="auto-strategy"
              label="Priorizar canais com mais usuários"
              checked={input.state.value === "most_users"}
              onChange={(value) => input.handleChange(value ? "most_users" : "first_available")}
              containerClassName="py-2"
            />
          )}
        </form.Field>
        <form.AppField name="resumePlaybackOnReconnect">
          {(input) => (
            <input.SwitchInput
              id="auto-resume"
              label="Retomar reprodução ao reconectar"
              containerClassName="py-2"
            />
          )}
        </form.AppField>
      </div>
      <div className="mt-5 grid gap-4 sm:grid-cols-3">
        <form.AppField name="idleTimeoutSeconds">
          {(input) => (
            <input.NumberInput
              id="auto-idle-timeout"
              label="Tempo máximo em canal vazio (s)"
              min={10}
            />
          )}
        </form.AppField>
        <form.AppField name="joinDelaySeconds">
          {(input) => (
            <input.NumberInput id="auto-join-delay" label="Espera para reconexão (s)" min={0} />
          )}
        </form.AppField>
        <form.AppField name="pollIntervalSeconds">
          {(input) => (
            <input.NumberInput
              id="auto-poll-interval"
              label="Intervalo de monitoramento (s)"
              min={1}
            />
          )}
        </form.AppField>
      </div>
      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <form.AppField name="channels">
          {(input) => (
            <input.TextArea id="auto-channels" label="Canais ignorados (um por linha)" rows={3} />
          )}
        </form.AppField>
        <form.AppField name="uids">
          {(input) => (
            <input.TextArea
              id="auto-uids"
              label="Bots e usuários ignorados (UID, um por linha)"
              rows={3}
            />
          )}
        </form.AppField>
      </div>
      <div className="mt-5 flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={save.isPending}>
          Salvar
        </Button>
        {save.isSuccess && <Alert tone="success">Configurações salvas.</Alert>}
        {save.isError && (
          <Alert>
            Não foi possível salvar o gerenciamento automático de canais. Revise os valores e tente
            novamente.
            <details className="mt-1">
              <summary className="cursor-pointer font-medium">Detalhes técnicos</summary>
              <p className="mt-1 break-words font-mono text-xs">
                {sanitizeTechnicalError((save.error as Error).message)}
              </p>
            </details>
          </Alert>
        )}
      </div>
    </Panel>
  );
}
