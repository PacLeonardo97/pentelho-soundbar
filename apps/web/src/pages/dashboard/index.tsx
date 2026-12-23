import type { BotStatus, Command as BotCommand, PaginatedResponse, Sound } from "@soundbot/shared";

import { Action } from "../../components/Action";
import { AutoChannelStatus } from "../../components/autoChannel/AutoChannelStatus";
import { Card } from "../../components/Card";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { muted } from "../../components/ui-styles";
import { useVideoStatus } from "../../features/video/hooks";
import { useApi } from "../../hooks/useApi";
import type { Channel, HistoryEntry, User } from "../../types/api";
import type { PlaybackStatus } from "../../types/music";

export function Dashboard() {
  const bot = useApi<BotStatus>("/bot/status"),
    sounds = useApi<Sound[]>("/sounds"),
    commands = useApi<BotCommand[]>("/commands"),
    users = useApi<User[]>("/teamspeak/users"),
    channels = useApi<Channel[]>("/teamspeak/channels"),
    play = useApi<PlaybackStatus, PlaybackStatus["current"]>(
      "/playback/status",
      (status) => status.current,
    ),
    video = useVideoStatus(),
    history = useApi<PaginatedResponse<HistoryEntry>>("/history?page=1&limit=8");
  const recent = history.data?.data ?? [];
  const activeVideo = video.status?.currentVideo;
  const nowPlaying = activeVideo
    ? `Vídeo: ${activeVideo.title}`
    : play.data
      ? `${play.data.musicId ? "Música" : "Som"}: ${play.data.title}`
      : "Nenhuma mídia tocando";

  return (
    <>
      <PageHeader title="Visão geral" />
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-3">
        <Card title="Conexão" value={bot.data?.connected ? "Online" : "Offline"} />
        <Card title="Canal" value={bot.data?.channelId || "—"} />
        <Card title="Usuários" value={users.data?.length ?? 0} />
        <Card title="Canais" value={channels.data?.length ?? 0} />
        <Card title="Sons" value={sounds.data?.length ?? 0} />
        <Card title="Comandos" value={commands.data?.length ?? 0} />
      </div>
      <AutoChannelStatus />
      <div className="mt-4 grid items-start gap-4 lg:grid-cols-2">
        <div className="grid gap-4">
          <Panel>
            <SectionHeading title="Reprodução" />
            <p className={muted}>{nowPlaying}</p>
            <div className="mt-5 flex flex-wrap gap-2">
              <Action
                label="Parar"
                path="/playback/stop"
                variant="secondary"
                errorHint="Não foi possível parar a reprodução. Verifique se o bot está conectado e tente novamente."
              />
              <Action
                label="Pular"
                path="/playback/skip"
                errorHint="Não foi possível pular para a próxima mídia. Verifique a fila e tente novamente."
              />
            </div>
          </Panel>
          <MediaQueue id="dashboard-queue-title" />
        </div>
        <Panel>
          <SectionHeading title="Histórico recente" />
          {recent.length === 0 ? (
            <Empty>Nada tocado ainda.</Empty>
          ) : (
            <ul className="divide-y divide-[#2c3749]">
              {recent.map((x) => (
                <li key={x.id} className="truncate py-2.5 text-sm text-slate-400">
                  <span className="text-slate-200">{x.title || "Áudio removido"}</span> · {x.status}{" "}
                  · {x.source}
                </li>
              ))}
            </ul>
          )}
        </Panel>
      </div>
    </>
  );
}
