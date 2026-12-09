import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";

import { cx } from "../../lib/class-names";
import { resourceOptions } from "../../lib/query-options";
import type { VoiceHistoryPage } from "../../types/voiceTriggers";
import { CountBadge, Empty, Panel, SectionHeading } from "../ui";
import { VideoPagination } from "../video/VideoPagination";

const statusCopy = {
  simulated: "Simulado",
  completed: "Executado",
  error: "Erro",
  ignored: "Ignorado",
};

export function VoiceHistory() {
  const [params, setParams] = useSearchParams();
  const requested = Number(params.get("voiceHistoryPage") ?? 1);
  const page = Number.isSafeInteger(requested) && requested > 0 ? requested : 1;
  const { data, error } = useQuery({
    ...resourceOptions<VoiceHistoryPage>(`/voice-triggers/history?page=${page}&limit=10`),
    placeholderData: keepPreviousData,
  });

  return (
    <Panel aria-labelledby="voice-history-title">
      <SectionHeading
        id="voice-history-title"
        title="Histórico de triggers"
        description="Somente eventos de comandos; conversas completas e áudio não são armazenados."
      >
        {data && <CountBadge value={data.meta.total} />}
      </SectionHeading>
      {error && !data ? (
        <Empty>Não foi possível carregar o histórico de voz.</Empty>
      ) : !data?.data.length ? (
        <Empty>Nenhum trigger foi reconhecido ainda.</Empty>
      ) : (
        <ul className="divide-y divide-[#2c3749]">
          {data.data.map((entry) => (
            <li
              key={entry.id}
              className="flex flex-col gap-2 py-3 first:pt-0 last:pb-0 sm:flex-row sm:items-center"
            >
              <div className="min-w-0 flex-1">
                <strong className="block truncate text-sm text-slate-100">
                  {entry.triggerName}
                </strong>
                {entry.spokenText && (
                  <span className="block truncate text-xs text-slate-300">
                    Ouvido: “{entry.spokenText}”
                  </span>
                )}
                <span className="block truncate text-xs text-slate-400">
                  {entry.spokenText ? `Resultado: ${entry.phraseMatched}` : entry.phraseMatched}
                </span>
                {entry.error && (
                  <span className="mt-1 block text-xs text-rose-300">{entry.error}</span>
                )}
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-3 text-xs text-slate-400">
                <span className="tabular-nums">{Math.round(entry.confidence * 100)}%</span>
                <span className="tabular-nums">{entry.latencyMs} ms</span>
                <time className="tabular-nums" dateTime={entry.executedAt}>
                  {new Date(entry.executedAt).toLocaleString("pt-BR")}
                </time>
                <span
                  className={cx(
                    "rounded-full border px-2 py-0.5",
                    entry.status === "error"
                      ? "border-rose-700 text-rose-300"
                      : entry.status === "ignored"
                        ? "border-slate-600 text-slate-300"
                        : "border-emerald-700 text-emerald-300",
                  )}
                >
                  {statusCopy[entry.status]}
                </span>
              </div>
            </li>
          ))}
        </ul>
      )}
      <VideoPagination
        meta={data?.meta}
        onPage={(next) =>
          setParams(
            (current) => {
              const updated = new URLSearchParams(current);
              updated.set("voiceHistoryPage", String(next));

              return updated;
            },
            { replace: true },
          )
        }
      />
    </Panel>
  );
}
