import type { Command as BotCommand, Sound } from "@soundbot/shared";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { z } from "zod";

import { Action } from "../../components/Action";
import {
  Alert,
  Button,
  ConfirmDialog,
  Empty,
  PageHeader,
  Panel,
  SectionHeading,
  Switch,
} from "../../components/ui";
import { muted } from "../../components/ui-styles";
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
  const deleteCommand = useResourceMutation();

  const [commandToDelete, setCommandToDelete] = useState<BotCommand | null>(null);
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
      <PageHeader
        title="Comandos"
        description="Escolha o som que o bot toca quando alguém escreve um comando no chat do TeamSpeak."
      />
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
          <div className="grid gap-2">
            <form.AppField name="name">
              {(input) => (
                <input.TextInput
                  id="command-name"
                  label="Nome"
                  required
                  minLength={2}
                  placeholder="Ex.: Risada"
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
          </div>
          <div className="min-w-0">
            <form.AppField name="sound">
              {(input) => (
                <input.SelectInput label="Som" id="command-sound" required>
                  <option value="">Selecione um som</option>
                  {sounds.map((x) => (
                    <option key={x.id} value={x.id}>
                      {x.name}
                    </option>
                  ))}
                </input.SelectInput>
              )}
            </form.AppField>
          </div>
          <form.AppField name="cooldown">
            {(input) => (
              <input.NumberInput id="command-cooldown" label="Cooldown (segundos)" min={0} />
            )}
          </form.AppField>
          {error && <Alert>{error}</Alert>}
          <Button className="mt-1">Criar</Button>
        </Panel>
        <Panel>
          <SectionHeading title="Comandos cadastrados" />
          {data.length === 0 && <Empty>Crie um comando e associe um som para começar.</Empty>}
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
                <div className="flex flex-wrap items-center gap-2">
                  <Switch
                    checked={Boolean(x.enabled)}
                    aria-label={`${x.enabled ? "Desativar" : "Ativar"} comando ${x.name}`}
                    onChange={(enabled) => {
                      change.mutate(
                        {
                          path: `/commands/${x.id}`,
                          method: "PATCH",
                          body: { enabled },
                        },
                        { onError: (error) => alert(error.message) },
                      );
                    }}
                  />
                  <Action label="Testar" path={`/commands/${x.id}/execute`} />
                  <Button
                    variant="danger"
                    disabled={deleteCommand.isPending}
                    onClick={() => {
                      deleteCommand.reset();
                      setCommandToDelete(x);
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

      <ConfirmDialog
        open={commandToDelete !== null}
        title="Excluir comando?"
        description={
          <>
            O comando{" "}
            <strong className="text-slate-100">
              {prefix} {commandToDelete?.trigger}
            </strong>{" "}
            será removido permanentemente.
          </>
        }
        variant="danger"
        confirmLabel="Excluir comando"
        pending={deleteCommand.isPending}
        error={deleteCommand.error?.message}
        onCancel={() => {
          setCommandToDelete(null);
          deleteCommand.reset();
        }}
        onConfirm={() => {
          if (!commandToDelete) return;

          deleteCommand.mutate(
            {
              path: `/commands/${commandToDelete.id}`,
              method: "DELETE",
            },
            {
              onSuccess: () => {
                setCommandToDelete(null);
              },
            },
          );
        }}
      />
    </>
  );
}
