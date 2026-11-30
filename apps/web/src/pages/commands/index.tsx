import type { Command as BotCommand, Sound } from "@soundbot/shared";
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useState } from "react";

import { Action } from "../../components/Action";
import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { field, labelText, muted } from "../../components/ui-styles";
import { useApi } from "../../hooks/useApi";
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
  const { data = [] } = useApi<BotCommand[]>("/commands");
  const { data: sounds = [] } = useApi<Sound[]>("/sounds");
  const { data: settings } = useApi<{ prefix: string }>("/settings");
  const prefix = settings?.prefix || "/pentelho";
  const [name, setName] = useState("");
  const [sound, setSound] = useState("");
  const [cooldown, setCooldown] = useState(5);
  const [error, setError] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setError("");
    try {
      await api("/commands", "POST", {
        name,
        sound_id: Number(sound),
        description: "",
        enabled: true,
        cooldown_seconds: cooldown,
      });
      await qc.invalidateQueries({ queryKey: ["/commands"] });
      setName("");
      setSound("");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <>
      <PageHeader title="Comandos" />
      <div className="grid items-start gap-4 lg:grid-cols-[minmax(320px,420px)_minmax(0,1fr)]">
        <Panel as="form" className="grid gap-4" onSubmit={submit}>
          <SectionHeading title="Novo comando" />
          <label className="grid gap-2">
            <span className={labelText}>Nome</span>
            <input
              className={field}
              required
              minLength={2}
              placeholder="Nome do comando, ex.: Risada"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            <span className={muted}>
              Será chamado no chat como{" "}
              <strong className="text-slate-200">
                {prefix} {commandSlug(name) || "nome"}
              </strong>
            </span>
          </label>
          <label className="grid gap-2">
            <span className={labelText}>Som</span>
            <select
              className={field}
              required
              value={sound}
              onChange={(e) => setSound(e.target.value)}
            >
              <option value="">Selecione um som</option>
              {sounds.map((x) => (
                <option key={x.id} value={x.id}>
                  {x.name}
                </option>
              ))}
            </select>
          </label>
          <label className="grid gap-2">
            <span className={labelText}>Cooldown (segundos)</span>
            <input
              className={field}
              type="number"
              min="0"
              value={cooldown}
              onChange={(e) => setCooldown(Number(e.target.value))}
            />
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
                      await api(`/commands/${x.id}`, "PATCH", {
                        enabled: !x.enabled,
                      });
                      void qc.invalidateQueries();
                    }}
                  >
                    {x.enabled ? "Desativar" : "Ativar"}
                  </Button>
                  <Button
                    variant="danger"
                    onClick={async () => {
                      if (confirm(`Excluir ${prefix} ${x.trigger}?`)) {
                        try {
                          await api(`/commands/${x.id}`, "DELETE");
                          await qc.invalidateQueries({ queryKey: ["/commands"] });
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
