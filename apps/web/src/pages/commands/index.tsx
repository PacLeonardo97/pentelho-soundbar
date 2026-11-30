import type { Command as BotCommand, Sound } from "@soundbot/shared";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { z } from "zod";

import { Action } from "../../components/Action";
import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { field, labelText, muted } from "../../components/ui-styles";
import { useAppForm } from "../../forms/form";
import { useApi } from "../../hooks/useApi";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { api } from "../../lib/api";
function commandSlug(name: string) {
  return name
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .trim()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 32);
}

export function Commands() {
  const qc = useQueryClient();
  const change = useResourceMutation();
  const { data = [] } = useApi<BotCommand[]>("/commands");
  const { data: sounds = [] } = useApi<Sound[]>("/sounds");
  const { data: settings } = useApi<{ prefix: string }>("/settings");
  const prefix = settings?.prefix || "/pentelho";
  const create = useMutation({
    mutationFn: (value: { name: string; sound: string; cooldown: number }) =>
      api("/commands", "POST", {
        name: value.name,
        sound_id: Number(value.sound),
        description: "",
        enabled: true,
        cooldown_seconds: value.cooldown,
      }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["/commands"] }),
  });
  const form = useAppForm({
    defaultValues: { name: "", sound: "", cooldown: 5 },
    validators: {
      onSubmit: z.object({
        name: z.string().min(2),
        sound: z.string().min(1),
        cooldown: z.number().min(0),
      }),
    },
    onSubmit: async ({ value }) => {
      try {
        await create.mutateAsync(value);
        form.reset({ ...value, name: "", sound: "" });
      } catch {
        /* Mutation errors are rendered below. */
      }
    },
  });
  const error = create.error?.message;

  return (
    <>
      <PageHeader title="Comandos" />
      <div className="grid items-start gap-4 lg:grid-cols-[minmax(320px,420px)_minmax(0,1fr)]">
        <Panel
          as="form"
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void form.handleSubmit();
          }}
        >
          <SectionHeading title="Novo comando" />
          <label htmlFor="command-name" className="grid gap-2">
            <span className={labelText}>Nome</span>
            <form.AppField name="name">
              {(input) => (
                <input.TextInput
                  id="command-name"
                  className={field}
                  required
                  minLength={2}
                  placeholder="Nome do comando, ex.: Risada"
                />
              )}
            </form.AppField>
            <span className={muted}>
              Será chamado no chat como{" "}
              <strong className="text-slate-200">
                {prefix}{" "}
                <form.Subscribe selector={(state) => state.values.name}>
                  {(name) => commandSlug(name) || "nome"}
                </form.Subscribe>
              </strong>
            </span>
          </label>
          <label htmlFor="command-sound" className="grid gap-2">
            <span className={labelText}>Som</span>
            <form.AppField name="sound">
              {(input) => (
                <input.SelectInput id="command-sound" className={field} required>
                  <option value="">Selecione um som</option>
                  {sounds.map((x) => (
                    <option key={x.id} value={x.id}>
                      {x.name}
                    </option>
                  ))}
                </input.SelectInput>
              )}
            </form.AppField>
          </label>
          <label htmlFor="command-cooldown" className="grid gap-2">
            <span className={labelText}>Cooldown (segundos)</span>
            <form.AppField name="cooldown">
              {(input) => (
                <input.NumberInput id="command-cooldown" className={field} type="number" min="0" />
              )}
            </form.AppField>
          </label>
          {error && <Alert>{error}</Alert>}
          <Button className="mt-1">Criar</Button>
        </Panel>
        <Panel>
          <SectionHeading title="Comandos cadastrados" />
          {data.length === 0 && <Empty>Nenhum comando ainda.</Empty>}
          <ul className="divide-y divide-[#2c3749]">
            {data.map((x) => (
              <li
                className="flex flex-col gap-3 py-4 first:pt-0 last:pb-0 sm:flex-row sm:items-center"
                key={x.id}
              >
                <div className="min-w-0 flex-1">
                  <strong className="block truncate text-slate-100">
                    {prefix} {x.trigger}
                  </strong>
                  <span className="block truncate text-sm text-slate-400">
                    {x.name} · {x.cooldown_seconds}s{!x.enabled && " · desativado"}
                  </span>
                </div>
                <div className="flex flex-wrap gap-2">
                  <Action label="Testar" path={`/commands/${x.id}/execute`} />
                  <Button
                    variant="secondary"
                    onClick={async () => {
                      change.mutate(
                        {
                          path: `/commands/${x.id}`,
                          method: "PATCH",
                          body: { enabled: !x.enabled },
                        },
                        { onError: (error) => alert(error.message) },
                      );
                    }}
                  >
                    {x.enabled ? "Desativar" : "Ativar"}
                  </Button>
                  <Button
                    variant="danger"
                    onClick={async () => {
                      if (confirm(`Excluir ${prefix} ${x.trigger}?`)) {
                        try {
                          await change.mutateAsync({ path: `/commands/${x.id}`, method: "DELETE" });
                        } catch (cause) {
                          alert(cause instanceof Error ? cause.message : String(cause));
                        }
                      }
                    }}
                  >
                    Excluir
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        </Panel>
      </div>
    </>
  );
}
