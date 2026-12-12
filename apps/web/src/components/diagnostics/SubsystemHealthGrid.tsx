import type {
  SubsystemHealth,
  SubsystemHealthStatus,
  WorkerProcessInfo,
} from "../../types/diagnostics";
import { Empty, Panel, SectionHeading } from "../ui";

const statusStyle: Record<SubsystemHealthStatus, { label: string; cls: string }> = {
  healthy: {
    label: "Saudável",
    cls: "border-emerald-500/30 bg-emerald-500/10 text-emerald-300",
  },
  degraded: {
    label: "Degradado",
    cls: "border-amber-500/30 bg-amber-500/10 text-amber-300",
  },
  unavailable: {
    label: "Indisponível",
    cls: "border-rose-500/30 bg-rose-500/10 text-rose-300",
  },
  disabled: {
    label: "Desativado",
    cls: "border-slate-500/30 bg-slate-500/10 text-slate-400",
  },
};

function formatRss(bytes?: number): string {
  if (bytes === undefined) return "—";

  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface SubsystemHealthGridProps {
  subsystems: SubsystemHealth[];
  workers: WorkerProcessInfo[];
}

export function SubsystemHealthGrid({ subsystems, workers }: SubsystemHealthGridProps) {
  return (
    <div className="grid gap-6">
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
        {subsystems.map((sub) => {
          const badge = statusStyle[sub.status];

          return (
            <Panel key={sub.id} className="grid gap-2">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <div className="font-medium text-slate-100">{sub.name}</div>
                  <div className="text-[11px] uppercase tracking-wider text-slate-500">
                    {sub.category}
                  </div>
                </div>
                <span
                  className={`inline-flex shrink-0 items-center rounded-full border px-2 py-0.5 text-[11px] font-medium ${badge.cls}`}
                >
                  {badge.label}
                </span>
              </div>
              <p className="text-sm text-slate-300">{sub.summary}</p>
              <div className="flex flex-wrap items-center gap-3 text-xs tabular-nums text-slate-500">
                {sub.latencyMs !== undefined && (
                  <span>Latência: {sub.latencyMs.toFixed(2)} ms</span>
                )}
                <span>Erros acumulados: {sub.errorCount}</span>
              </div>
            </Panel>
          );
        })}
      </div>

      <Panel className="grid gap-3">
        <SectionHeading title="Processos Filhos & Workers Supervisionados">
          <span className="text-xs font-normal text-slate-400 tabular-nums">
            {workers.length} registrados
          </span>
        </SectionHeading>
        {workers.length === 0 ? (
          <Empty>Nenhum worker ou processo filho ativo.</Empty>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead>
                <tr className="border-b border-[#293244] text-xs uppercase tracking-wider text-slate-400">
                  <th className="py-2 pr-4">Nome</th>
                  <th className="py-2 pr-4">Tipo</th>
                  <th className="py-2 pr-4">Estado</th>
                  <th className="py-2 pr-4">PID</th>
                  <th className="py-2 pr-4">RSS</th>
                  <th className="py-2 pr-4">Detalhes</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[#293244]/60">
                {workers.map((w) => (
                  <tr key={w.id} className="text-slate-300">
                    <td className="py-2.5 pr-4 font-medium text-slate-100">{w.name}</td>
                    <td className="py-2.5 pr-4 text-xs text-slate-400">{w.kind}</td>
                    <td className="py-2.5 pr-4">
                      <span className="rounded-md bg-[#1f2c46] px-2 py-0.5 text-xs text-slate-200">
                        {w.state}
                      </span>
                    </td>
                    <td className="py-2.5 pr-4 tabular-nums text-slate-400">{w.pid ?? "—"}</td>
                    <td className="py-2.5 pr-4 tabular-nums text-slate-400">
                      {formatRss(w.rssBytes)}
                    </td>
                    <td
                      className="max-w-xs truncate py-2.5 pr-4 text-xs text-slate-400"
                      title={w.detail}
                    >
                      {w.detail ?? "—"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </div>
  );
}
