import type { OverviewResponse } from "@soundbot/shared";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { Action } from "../../components/Action";
import { AutoChannelStatus } from "../../components/autoChannel/AutoChannelStatus";
import { Card } from "../../components/Card";
import { MediaQueue } from "../../components/queue/MediaQueue";
import { Empty, PageHeader, Panel, SectionHeading } from "../../components/ui";
import { muted } from "../../components/ui-styles";
import { typedApi } from "../../lib/api";
import type { AutoChannelStatus as AutoChannelStatusModel } from "../../types/autoChannel";

function formatNowPlaying(data: OverviewResponse | undefined): string {
  const activeVideo = data?.video?.currentVideo;
  if (activeVideo) return `Vídeo: ${activeVideo.title}`;

  const current = data?.playback?.current;
  if (current) return `${current.musicId ? "Música" : "Som"}: ${current.title}`;

  return "Nenhuma mídia tocando";
}

function DashboardStatsGrid({ data }: { data: OverviewResponse | undefined }) {
  const counts = data?.counts;

  return (
    <div className="grid grid-cols-2 gap-4 lg:grid-cols-3">
      <Card title="Conexão" value={data?.bot?.connected ? "Online" : "Offline"} />
      <Card title="Canal" value={data?.bot?.channelId || "—"} />
      <Card title="Usuários" value={counts?.users ?? 0} />
      <Card title="Canais" value={counts?.channels ?? 0} />
      <Card title="Sons" value={counts?.sounds ?? 0} />
      <Card title="Comandos" value={counts?.commands ?? 0} />
    </div>
  );
}

export function Dashboard() {
  const overview = useQuery({
    queryKey: ["/overview"],
    queryFn: ({ signal }) => typedApi("/api/overview", "get", undefined, { signal }),
    staleTime: 15_000,
    placeholderData: keepPreviousData,
  });
  const data = overview.data;
  const recent = data?.recentHistory ?? [];

  return (
    <>
      <PageHeader title="Visão geral" />
      <DashboardStatsGrid data={data} />
      <AutoChannelStatus
        status={(data?.autoChannel as AutoChannelStatusModel | undefined) ?? null}
      />
      <div className="mt-4 grid grid-cols-1 items-start gap-4 lg:grid-cols-2">
        <div>
          <Panel>
            <SectionHeading title="Reprodução" />
            <p className={muted}>{formatNowPlaying(data)}</p>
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
