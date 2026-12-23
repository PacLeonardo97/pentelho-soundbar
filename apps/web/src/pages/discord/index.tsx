import { Alert, Button, Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { useResourceMutation } from "../../hooks/useResourceMutation";
import { cx } from "../../lib/class-names";
import type { DiscordGuild, DiscordStatus } from "../../types/api";

function formatUserCount(count: number) {
  if (count === 0) return "Vazio";
  if (count === 1) return "1 pessoa no canal";

  return `${count} pessoas no canal`;
}

function statusHeadline(status: DiscordStatus | undefined) {
  if (status?.connected) {
    const channel = status.activeChannelName ? ` · Canal ${status.activeChannelName}` : "";

    return `Conectado como ${status.botUsername ?? "Bot"}${channel}`;
  }

  return status?.enabled ? "Conectando ao Discord..." : "Desativado";
}

function statusDotClass(status: DiscordStatus | undefined) {
  if (status?.connected) return "bg-emerald-400";
  if (status?.enabled) return "bg-amber-400";

  return "bg-slate-500";
}

function DiscordGuildSection({
  guild,
  activeChannelId,
  disabled,
  onJoin,
}: {
  guild: DiscordGuild;
  activeChannelId: string | null;
  disabled: boolean;
  onJoin: (guildId: string, channelId: string) => void;
}) {
  return (
    <div className="min-w-0">
      <h3 className="mb-2 text-sm font-semibold text-slate-200">{guild.name}</h3>
      {!guild.voiceChannels.length ? (
        <p className="text-sm text-slate-400">Nenhum canal de voz disponível.</p>
      ) : (
        <ul className="divide-y divide-[#2c3749]">
          {guild.voiceChannels.map((channel) => {
            const isHere = activeChannelId === channel.id;

            return (
              <li
                key={channel.id}
                className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-4 py-3 first:pt-0 last:pb-0"
              >
                <div className="min-w-0">
                  <strong className="block truncate text-slate-100">{channel.name}</strong>
                  <span className="block truncate text-sm text-slate-400">
                    {formatUserCount(channel.userCount)}
                  </span>
                </div>
                <Button
                  variant={isHere ? "subtle" : "primary"}
                  disabled={disabled}
                  onClick={() => onJoin(guild.id, channel.id)}
                >
                  {isHere ? "No canal" : "Entrar"}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

export function Discord() {
  const voiceAction = useResourceMutation();
  const statusQuery = useApi<DiscordStatus>("/discord/status");
  const status = statusQuery.data;
  const enabled = Boolean(status?.enabled);
  const connected = Boolean(status?.connected);
  const activeChannelId = status?.activeChannelId ?? null;
  const guilds = status?.guilds ?? [];

  function handleJoin(guildId: string, channelId: string) {
    voiceAction.mutate({ path: "/discord/join", method: "POST", body: { guildId, channelId } });
  }

  return (
    <>
      <PageHeader
        title="Discord"
        description="Conecte o bot a um canal de voz do Discord para ouvir sons, músicas e o áudio dos vídeos da fila."
      />
      <div className="grid gap-4">
        <Panel>
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0">
              <p className="flex items-center gap-2 text-slate-200">
                <span className={cx("size-2.5 shrink-0 rounded-full", statusDotClass(status))} />
                {statusHeadline(status)}
              </p>
              <p className="mt-2 text-sm text-slate-300">
                {enabled
                  ? "Sons, músicas e o áudio dos vídeos da fila são reproduzidos no canal conectado. Você também pode usar !entrar ou !sair no chat do servidor."
                  : "Defina a variável DISCORD_BOT_TOKEN no servidor e reinicie o backend para habilitar a integração com o Discord."}
              </p>
            </div>
            {activeChannelId && (
              <Button
                variant="secondary"
                disabled={voiceAction.isPending}
                onClick={() => voiceAction.mutate({ path: "/discord/leave", method: "POST" })}
              >
                Sair do canal
              </Button>
            )}
          </div>
          {status?.lastError && (
            <div className="mt-4">
              <Alert tone="error">{status.lastError}</Alert>
            </div>
          )}
          {voiceAction.error && (
            <div className="mt-4">
              <Alert tone="error">
                Não foi possível atualizar o canal de voz do Discord. Confira se o bot tem permissão
                de conectar e falar no canal escolhido.
                <details>
                  <summary>Detalhes técnicos</summary>
                  {voiceAction.error.message}
                </details>
              </Alert>
            </div>
          )}
        </Panel>

        <Panel>
          <SectionHeading title="Servidores e canais de voz" />
          {!connected ? (
            <Empty>
              {enabled
                ? "Aguardando o bot listar os servidores do Discord..."
                : "Configure o DISCORD_BOT_TOKEN para visualizar os servidores disponíveis."}
            </Empty>
          ) : !guilds.length ? (
            <Empty>
              Nenhum servidor encontrado. Convide o bot para um servidor com permissões de ver
              canais, conectar e falar.
            </Empty>
          ) : (
            <div className="grid gap-6">
              {guilds.map((guild) => (
                <DiscordGuildSection
                  key={guild.id}
                  guild={guild}
                  activeChannelId={activeChannelId}
                  disabled={voiceAction.isPending}
                  onJoin={handleJoin}
                />
              ))}
            </div>
          )}
        </Panel>
      </div>
    </>
  );
}
