import type { PaginatedResponse } from "@soundbot/shared";
import { AudioLines, Music2 } from "lucide-react";
import { useSearchParams } from "react-router-dom";

import { Alert, Button, Empty, PageHeader, Panel } from "../../components/ui";
import { useApi } from "../../hooks/useApi";
import { cx } from "../../lib/class-names";

type HistoryEntry = {
  id: number;
  kind: "sound" | "music";
  title: string;
  artist: string | null;
  requested_by: string;
  requested_name: string | null;
  source: string;
  status: string;
  error_message: string | null;
  played_at: string;
  command_name: string | null;
};

const statusLabel: Record<string, string> = {
  queued: "Na fila",
  playing: "Tocando",
  completed: "Concluído",
  error: "Falhou",
  cancelled: "Cancelado",
  interrupted: "Interrompido",
};

const statusTone: Record<string, string> = {
  completed: "border-emerald-700 text-emerald-300",
  playing: "border-blue-600 text-blue-200",
  error: "border-rose-700 text-rose-300",
};

export function History() {
  const [params, setParams] = useSearchParams();
  const requested = Number(params.get("page") ?? 1);
  const page = Number.isSafeInteger(requested) && requested > 0 ? requested : 1;
  const setPage = (next: number) => setParams({ page: String(next) });
  const {
    data: response,
    isPending,
    error,
  } = useApi<PaginatedResponse<HistoryEntry>>(`/history?page=${page}&limit=20`);
  const data = response?.data ?? [];

  return (
    <>
      <PageHeader title="Histórico" />
      <Panel>
        {isPending && <p role="status">Carregando histórico…</p>}
        {error && <Alert>{error.message}</Alert>}
        {!isPending && !error && data.length === 0 && (
          <Empty>Nenhuma reprodução registrada ainda.</Empty>
        )}
        <ul className="divide-y divide-[#2c3749]">
          {data.map((item) => (
            <li
              className="flex flex-wrap items-start gap-4 py-4 first:pt-0 last:pb-0 sm:flex-nowrap sm:items-center"
              key={`${item.kind}-${item.id}`}
            >
              <div className="grid size-11 shrink-0 place-items-center rounded-xl bg-[#223252] text-indigo-300">
                {item.kind === "music" ? <Music2 size={19} /> : <AudioLines size={19} />}
              </div>
              <div className="grid min-w-0 flex-1 gap-1">
                <strong className="truncate text-slate-100">{item.title}</strong>
                <span className="text-sm text-slate-400">
                  {item.artist ? `${item.artist} · ` : ""}Solicitado por{" "}
                  {item.requested_name || item.requested_by}
                </span>
                <small className="text-xs text-slate-500">
                  {item.source === "teamspeak"
                    ? `TeamSpeak${item.command_name ? ` · /pentelho ${item.command_name}` : ""}`
                    : item.source === "web"
                      ? "Painel"
                      : item.source}{" "}
                  · {item.played_at}
                </small>
                {item.error_message && (
                  <small className="text-xs text-rose-300">{item.error_message}</small>
                )}
              </div>
              <span
                className={cx(
                  "ml-15 shrink-0 whitespace-nowrap rounded-full border px-3 py-1 text-xs sm:ml-0",
                  statusTone[item.status] || "border-slate-600 text-slate-300",
                )}
              >
                {statusLabel[item.status] || item.status}
              </span>
            </li>
          ))}
        </ul>
        {response && (
          <nav
            aria-label="Paginação do histórico"
            className="mt-5 flex flex-wrap items-center justify-between gap-3"
          >
            <span className="text-sm text-slate-400">
              Página {response.meta.page} de {Math.max(1, response.meta.totalPages)} ·{" "}
              {response.meta.total} registros
            </span>
            <div className="flex gap-2">
              <Button
                variant="secondary"
                disabled={!response.meta.hasPreviousPage}
                onClick={() => setPage(page - 1)}
              >
                Anterior
              </Button>
              <Button
                variant="secondary"
                disabled={!response.meta.hasNextPage}
                onClick={() => setPage(page + 1)}
              >
                Próxima
              </Button>
            </div>
          </nav>
        )}
      </Panel>
    </>
  );
}
