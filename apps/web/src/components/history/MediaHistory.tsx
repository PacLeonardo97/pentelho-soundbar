import type { ActivityHistoryEntry, PaginatedResponse } from "@soundbot/shared";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { AudioLines, Music2 } from "lucide-react";
import { useSearchParams } from "react-router-dom";

import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import { HistorySourceLink } from "../HistorySourceLink";
import { CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoPagination } from "../video/VideoPagination";

type MediaHistoryKind = "sound" | "music";

const statusLabel: Record<string, string> = {
  queued: "Na fila",
  playing: "Tocando",
  completed: "Concluído",
  error: "Falhou",
  cancelled: "Cancelado",
  interrupted: "Interrompido",
  stopped: "Parado",
};

const statusTone: Record<string, string> = {
  completed: "border-emerald-700 text-emerald-300",
  playing: "border-blue-600 text-blue-200",
  error: "border-rose-700 text-rose-300",
};

const copy: Record<MediaHistoryKind, { description: string; empty: string }> = {
  sound: {
    description: "Sons reproduzidos recentemente no canal.",
    empty: "Nenhum som foi reproduzido ainda.",
  },
  music: {
    description: "Músicas reproduzidas recentemente no canal.",
    empty: "Nenhuma música foi reproduzida ainda.",
  },
};

export function historyPath(kind: MediaHistoryKind, page: number) {
  return `/history?page=${page}&limit=20&kind=${kind}`;
}

function parseDate(value: string) {
  return new Date(/(?:Z|[+-]\d{2}:\d{2})$/.test(value) ? value : value.replace(" ", "T") + "Z");
}

export function MediaHistory({ kind }: { kind: MediaHistoryKind }) {
  const [params, setParams] = useSearchParams();
  const requested = Number(params.get("historyPage") ?? 1);
  const page = Number.isSafeInteger(requested) && requested > 0 ? requested : 1;
  const setPage = (next: number) =>
    setParams(
      (current) => {
        const updated = new URLSearchParams(current);
        updated.set("historyPage", String(next));

        return updated;
      },
      { replace: true },
    );
  const { data, error } = useQuery({
    ...resourceOptions<PaginatedResponse<ActivityHistoryEntry>>(historyPath(kind, page)),
    placeholderData: keepPreviousData,
  });
  const titleId = `${kind}-history-title`;
  const Icon = kind === "music" ? Music2 : AudioLines;

  return (
    <Panel aria-labelledby={titleId}>
      <SectionHeading id={titleId} title="Histórico" description={copy[kind].description}>
        {data && <CountBadge value={data.meta.total} />}
      </SectionHeading>
      {error && !data ? (
        <Empty>Não foi possível carregar o histórico.</Empty>
      ) : !data?.data.length ? (
        <Empty>{copy[kind].empty}</Empty>
      ) : (
        <ul className="divide-y divide-[#2d3b50]">
          {data.data.map((item) => {
            const date = parseDate(item.played_at);
            const sourceUrl = item.metadata?.source_url;

            return (
              <li
                key={item.entry_id ?? `${item.kind}-${item.id}`}
                className="flex items-center gap-3 py-3 first:pt-0 last:pb-0"
              >
                <div className="grid size-10 shrink-0 place-items-center rounded-lg bg-[#223252] text-indigo-300">
                  <Icon size={18} />
                </div>
                <div className="grid min-w-0 flex-1 gap-0.5">
                  <strong className="truncate text-sm text-slate-100">{item.title}</strong>
                  <span className="truncate text-xs text-slate-400">
                    {item.artist ? `${item.artist} · ` : ""}
                    {item.source === "web"
                      ? "admin"
                      : item.requested_name || item.requested_by} ·{" "}
                    <time dateTime={date.toISOString()} className="tabular-nums">
                      {date.toLocaleString("pt-BR")}
                    </time>
                  </span>
                  {typeof sourceUrl === "string" && <HistorySourceLink url={sourceUrl} />}
                  {item.error_message && (
                    <small className="text-xs text-rose-300">{item.error_message}</small>
                  )}
                </div>
                <span
                  className={cx(
                    "shrink-0 whitespace-nowrap rounded-full border px-2.5 py-0.5 text-xs",
                    statusTone[item.status] || "border-slate-600 text-slate-300",
                  )}
                >
                  {statusLabel[item.status] || item.status}
                </span>
              </li>
            );
          })}
        </ul>
      )}
      <VideoPagination meta={data?.meta} onPage={setPage} />
    </Panel>
  );
}
