import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { z } from "zod";

import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { api } from "../../lib/api";
import type { AutoChannelSettings as S } from "../../types/autoChannel";
import { Alert, Button, Panel, SectionHeading } from "../ui";
import { field, labelText } from "../ui-styles";

const list = (s: string) =>
  s
    .split(/[\n,]/)
    .map((x) => x.trim())
    .filter(Boolean);

function Toggle({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <label className="flex items-center justify-between gap-4 py-2 text-sm text-slate-200">
      {label}
      <input
        type="checkbox"
        className="size-5 accent-blue-500"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

function NumberField({
  label,
  value,
  min,
  onChange,
}: {
  label: string;
  value: number;
  min: number;
  onChange: (v: number) => void;
}) {
  return (
    <label className="grid gap-1.5">
      <span className={labelText}>{label}</span>
      <input
        type="number"
        min={min}
        className={field}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
      />
    </label>
  );
}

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
        <form.Field name="enabled">
          {(input) => (
            <Toggle
              label="Ativar gerenciamento automático"
              checked={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
        <form.Field name="disconnectWhenEmpty">
          {(input) => (
            <Toggle
              label="Desconectar quando o servidor estiver vazio"
              checked={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
        <form.Field name="selectionStrategy">
          {(input) => (
            <Toggle
              label="Priorizar canais com mais usuários"
              checked={input.state.value === "most_users"}
              onChange={(value) => input.handleChange(value ? "most_users" : "first_available")}
            />
          )}
        </form.Field>
        <form.Field name="resumePlaybackOnReconnect">
          {(input) => (
            <Toggle
              label="Retomar reprodução ao reconectar"
              checked={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
      </div>
      <div className="mt-5 grid gap-4 sm:grid-cols-3">
        <form.Field name="idleTimeoutSeconds">
          {(input) => (
            <NumberField
              label="Tempo máximo em canal vazio (s)"
              min={10}
              value={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
        <form.Field name="joinDelaySeconds">
          {(input) => (
            <NumberField
              label="Espera para reconexão (s)"
              min={0}
              value={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
        <form.Field name="pollIntervalSeconds">
          {(input) => (
            <NumberField
              label="Intervalo de monitoramento (s)"
              min={1}
              value={input.state.value}
              onChange={input.handleChange}
            />
          )}
        </form.Field>
      </div>
      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <label htmlFor="auto-channels" className="grid gap-1.5">
          <span className={labelText}>Canais ignorados (um por linha)</span>
          <form.AppField name="channels">
            {(input) => (
              <input.TextArea id="auto-channels" rows={3} className={`${field} h-auto py-2`} />
            )}
          </form.AppField>
        </label>
        <label htmlFor="auto-uids" className="grid gap-1.5">
          <span className={labelText}>Bots e usuários ignorados (UID, um por linha)</span>
          <form.AppField name="uids">
            {(input) => (
              <input.TextArea id="auto-uids" rows={3} className={`${field} h-auto py-2`} />
            )}
          </form.AppField>
        </label>
      </div>
      <div className="mt-5 flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={save.isPending}>
          Salvar
        </Button>
        {save.isSuccess && <Alert tone="success">Configurações salvas.</Alert>}
        {save.isError && <Alert>{(save.error as Error).message}</Alert>}
      </div>
    </Panel>
  );
}
