import type { BotStatus } from "@soundbot/shared";

import { Action } from "../../components/Action";
import { AutoChannelStatus } from "../../components/autoChannel/AutoChannelStatus";
import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { cx } from "../../lib/class-names";
import type { Channel, User } from "../../types/api";

export function TeamSpeak() {
  const join = useResourceMutation();
  const bot = useApi<BotStatus>("/bot/status"),
    channels = useApi<Channel[]>("/teamspeak/channels"),
    users = useApi<User[]>("/teamspeak/users");
  const connected = Boolean(bot.data?.connected);

  return (
    <>
      <PageHeader
        title="Conexão ao TeamSpeak"
        description="Conecte o bot ao seu servidor e veja os canais disponíveis."
      />
      <div className="grid gap-4">
        <Panel>
          <p className="flex items-center gap-2 text-slate-300">
            <span
              className={cx("size-2.5 rounded-full", connected ? "bg-emerald-400" : "bg-slate-500")}
            />
            {connected ? "Conectado" : "Desconectado"} · Canal {bot.data?.channelId || "—"}
          </p>
          {!connected && (
            <p className="mt-2 text-sm text-slate-300">
              Selecione Conectar para levar o bot ao canal padrão. Se falhar, confira o endereço e a
              porta em Configurações.
            </p>
          )}
          <div className="mt-5 flex flex-wrap gap-2">
            <Action
              label="Conectar"
              path="/bot/connect"
              errorHint="O bot não conseguiu se conectar. Confira o endereço e a porta do TeamSpeak em Configurações e tente novamente."
            />
            <Action label="Desconectar" path="/bot/disconnect" variant="secondary" />
            <Action
              label="Reconectar"
              path="/bot/reconnect"
              variant="secondary"
              errorHint="O bot não conseguiu voltar ao servidor. Confira se o TeamSpeak está disponível e tente novamente."
            />
          </div>
        </Panel>
        <AutoChannelStatus />
        <Panel>
          <SectionHeading title="Canais" />
          {join.error && (
            <Alert tone="error">
              O bot não conseguiu entrar no canal. Confira se ele está conectado e tem permissão
              para entrar.
              <details>
                <summary>Detalhes técnicos</summary>
                {join.error.message}
              </details>
            </Alert>
          )}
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
                      join.mutate({ path: "/bot/join", method: "POST", body: { channelId: c.id } });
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
