import { useForm } from "@tanstack/react-form";
import { RefreshCw } from "lucide-react";

import type { DiagnosticsLogsFilter, StructuredLogEntry } from "../../types/diagnostics";
import { Button, Empty, Panel, SectionHeading, TextField } from "../ui";

const levelStyle: Record<string, string> = {
  ERROR: "border-rose-500/30 bg-rose-500/10 text-rose-300",
  WARN: "border-amber-500/30 bg-amber-500/10 text-amber-300",
  INFO: "border-sky-500/30 bg-sky-500/10 text-sky-300",
  DEBUG: "border-slate-500/30 bg-slate-500/10 text-slate-300",
};

interface StructuredLogsPanelProps {
  entries: StructuredLogEntry[];
  retentionCap: number;
  filters: DiagnosticsLogsFilter;
  onApplyFilters: (next: DiagnosticsLogsFilter) => void;
  onRefresh: () => void;
  isFetching: boolean;
}

export function StructuredLogsPanel({
  entries,
  retentionCap,
  filters,
  onApplyFilters,
  onRefresh,
  isFetching,
}: StructuredLogsPanelProps) {
  const form = useForm({
    defaultValues: {
      level: filters.level ?? "ALL",
      category: filters.category ?? "ALL",
      q: filters.q ?? "",
    },
    onSubmit: ({ value }) => {
      onApplyFilters({
        level: value.level,
        category: value.category,
        q: value.q,
        limit: 100,
      });
    },
  });

  return (
    <Panel className="grid gap-4">
      <SectionHeading title="Logs Estruturados Sanitizados">
        <span className="text-xs font-normal text-slate-400 tabular-nums">
          {entries.length} exibidos · limite {retentionCap}
        </span>
      </SectionHeading>

      <form
        className="grid grid-cols-1 gap-3 md:grid-cols-4"
        onSubmit={(e) => {
          e.preventDefault();
          void form.handleSubmit();
        }}
      >
        <form.Field name="level">
          {(field) => (
            <label className="grid gap-1 text-xs text-slate-400">
              <span>Nível</span>
              <select
                value={field.state.value}
                onChange={(e) => {
                  field.handleChange(e.target.value);
                  onApplyFilters({ ...filters, level: e.target.value, limit: 100 });
                }}
                className="h-10 rounded-lg border border-[#293244] bg-[#0d1320] px-3 text-sm text-slate-100 outline-none focus:border-sky-500"
              >
                <option value="ALL">Todos</option>
                <option value="ERROR">ERROR</option>
                <option value="WARN">WARN</option>
                <option value="INFO">INFO</option>
                <option value="DEBUG">DEBUG</option>
              </select>
            </label>
          )}
        </form.Field>

        <form.Field name="category">
          {(field) => (
            <label className="grid gap-1 text-xs text-slate-400">
              <span>Categoria</span>
              <select
                value={field.state.value}
                onChange={(e) => {
                  field.handleChange(e.target.value);
                  onApplyFilters({ ...filters, category: e.target.value, limit: 100 });
                }}
                className="h-10 rounded-lg border border-[#293244] bg-[#0d1320] px-3 text-sm text-slate-100 outline-none focus:border-sky-500"
              >
                <option value="ALL">Todas</option>
                <option value="system">system</option>
                <option value="http">http</option>
                <option value="websocket">websocket</option>
                <option value="teamspeak">teamspeak</option>
              </select>
            </label>
          )}
        </form.Field>

        <form.Field name="q">
          {(field) => (
            <TextField
              label="Buscar mensagem ou correlation ID"
              value={field.state.value}
              onChange={(e) => field.handleChange(e.target.value)}
              placeholder="ex: 500 ou correlation-id"
            />
          )}
        </form.Field>

        <div className="flex items-end gap-2">
          <Button type="submit" variant="primary" className="h-10 flex-1">
            Filtrar
          </Button>
          <Button
            type="button"
            variant="secondary"
            className="h-10"
            onClick={onRefresh}
            disabled={isFetching}
            title="Atualizar logs"
          >
            <RefreshCw size={15} className={isFetching ? "animate-spin" : ""} />
          </Button>
        </div>
      </form>

      {entries.length === 0 ? (
        <Empty>
          Nenhum evento de log para os filtros aplicados. Os logs diagnósticos registram eventos
          estruturados de ciclo de vida, erros HTTP 5xx e alertas de WebSocket.
        </Empty>
      ) : (
        <div className="grid max-h-[480px] gap-2 overflow-y-auto pr-1">
          {entries.map((entry) => (
            <div
              key={entry.id}
              className="grid gap-1 rounded-lg border border-[#293244] bg-[#0d1320] p-3 text-xs"
            >
              <div className="flex flex-wrap items-center gap-2">
                <span
                  className={`rounded border px-1.5 py-0.5 text-[10px] font-semibold ${
                    levelStyle[entry.level] ?? levelStyle.DEBUG
                  }`}
                >
                  {entry.level}
                </span>
                <span className="rounded bg-[#1f2c46] px-1.5 py-0.5 text-[11px] text-slate-300">
                  {entry.category}
                </span>
                <span className="tabular-nums text-slate-500">
                  {new Date(entry.timestamp).toLocaleString()}
                </span>
                {entry.correlationId && (
                  <span className="ml-auto font-mono text-[11px] text-sky-300">
                    corr:{entry.correlationId}
                  </span>
                )}
              </div>
              <div className="text-sm text-slate-100">{entry.message}</div>
              {entry.metadata && (
                <pre className="overflow-x-auto rounded bg-[#101725] p-2 font-mono text-[11px] text-slate-400">
                  {JSON.stringify(entry.metadata)}
                </pre>
              )}
            </div>
          ))}
        </div>
      )}
    </Panel>
  );
}
