import type { BotStatus } from "@soundbot/shared";
import { useQueryClient } from "@tanstack/react-query";

import { Action } from "../../components/Action";
import { Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { api } from "../../lib/api";
import { cx } from "../../lib/class-names";
import type { Channel, User } from "../../types/api";

export function TeamSpeak() {
  const qc = useQueryClient(),
    bot = useApi<BotStatus>("/bot/status"),
    channels = useApi<Channel[]>("/teamspeak/channels"),
    users = useApi<User[]>("/teamspeak/users");
  const connected = Boolean(bot.data?.connected);

  return (
    <>
      <PageHeader title="TeamSpeak" />
      <div className="grid gap-4">
        <Panel>
          <p className="flex items-center gap-2 text-slate-300">
            <span
              className={cx("size-2.5 rounded-full", connected ? "bg-emerald-400" : "bg-slate-500")}
            />
            {connected ? "Conectado" : "Desconectado"} · Canal {bot.data?.channelId || "—"}
          </p>
          <div className="mt-5 flex flex-wrap gap-2">
            <Action label="Conectar" path="/bot/connect" />
            <Action label="Desconectar" path="/bot/disconnect" variant="secondary" />
            <Action label="Reconectar" path="/bot/reconnect" variant="secondary" />
          </div>
        </Panel>
        <Panel>
          <SectionHeading title="Canais" />
          {!channels.data?.length && <Empty>Nenhum canal encontrado.</Empty>}
          <ul className="divide-y divide-[#2c3749]">
            {channels.data?.map((c) => {
              const here = users.data
                ?.filter((u) => u.channelId === c.id)
                .map((u) => u.name)
                .join(", ");

              return (
                <li
                  className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-4 py-3 first:pt-0 last:pb-0"
                  key={c.id}
                >
                  <div className="min-w-0">
                    <strong className="block truncate text-slate-100">{c.name}</strong>
                    <span className="block truncate text-sm text-slate-400">{here || "Vazio"}</span>
                  </div>
                  <Button
                    variant={bot.data?.channelId === c.id ? "subtle" : "primary"}
                    onClick={async () => {
                      await api("/bot/join", "POST", { channelId: c.id });
                      void Promise.all(
                        ["/bot/status", "/teamspeak/users", "/auto-channel/status"].map((key) =>
                          qc.invalidateQueries({ queryKey: [key] }),
                        ),
                      );
                    }}
                  >
                    Entrar
                  </Button>
                </li>
              );
            })}
          </ul>
        </Panel>
      </div>
    </>
  );
}
