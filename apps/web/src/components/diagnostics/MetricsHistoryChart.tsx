import type { MetricsHistoryPoint } from "../../types/diagnostics";
import { Empty, Panel } from "../ui";

interface SparklineCardProps {
  title: string;
  unit: string;
  values: Array<number | null>;
  strokeClass: string;
  formatValue: (v: number) => string;
}

function SparklineCard({ title, unit, values, strokeClass, formatValue }: SparklineCardProps) {
  const valid = values
    .map((val, idx) => (val !== null && Number.isFinite(val) ? { idx, val } : null))
    .filter((item): item is { idx: number; val: number } => item !== null);

  const width = 320;
  const height = 84;
  const pad = 6;

  const latest = valid.length > 0 ? valid[valid.length - 1].val : null;
  const min = valid.length > 0 ? Math.min(...valid.map((v) => v.val)) : 0;
  const max = valid.length > 0 ? Math.max(...valid.map((v) => v.val)) : 1;
  const span = Math.max(max - min, 0.001);

  const pointsAttr =
    valid.length > 1
      ? valid
          .map((p) => {
            const x = pad + (p.idx / Math.max(values.length - 1, 1)) * (width - pad * 2);
            const y = height - pad - ((p.val - min) / span) * (height - pad * 2);

            return `${x.toFixed(1)},${y.toFixed(1)}`;
          })
          .join(" ")
      : "";

  return (
    <Panel className="grid gap-2">
      <div className="flex items-baseline justify-between gap-2">
        <span className="text-xs uppercase tracking-wider text-slate-400">{title}</span>
        <span className="text-sm font-semibold tabular-nums text-slate-100">
          {latest !== null ? `${formatValue(latest)} ${unit}` : "Indisponível"}
        </span>
      </div>
      <div className="h-[84px] w-full overflow-hidden rounded-lg bg-[#0d1320] p-1">
        {valid.length < 2 ? (
          <div className="flex h-full items-center justify-center text-xs text-slate-500">
            {valid.length === 0 ? "Sem medições neste ambiente" : "Coletando amostras..."}
          </div>
        ) : (
          <svg
            viewBox={`0 0 ${width} ${height}`}
            className="h-full w-full"
            preserveAspectRatio="none"
            role="img"
            aria-label={`Gráfico histórico de ${title}`}
          >
            <polyline
              fill="none"
              strokeWidth="2"
              strokeLinejoin="round"
              strokeLinecap="round"
              className={strokeClass}
              points={pointsAttr}
            />
          </svg>
        )}
      </div>
      {valid.length > 0 && (
        <div className="flex justify-between text-[11px] tabular-nums text-slate-500">
          <span>
            Mín: {formatValue(min)} {unit}
          </span>
          <span>
            Máx: {formatValue(max)} {unit}
          </span>
        </div>
      )}
    </Panel>
  );
}

interface MetricsHistoryChartProps {
  points: MetricsHistoryPoint[];
  retentionCap: number;
}

export function MetricsHistoryChart({ points, retentionCap }: MetricsHistoryChartProps) {
  if (points.length === 0) {
    return (
      <Panel>
        <Empty>
          Aguardando amostras do histórico. O coletor registra um ponto a cada 5 segundos com
          retenção limitada em memória.
        </Empty>
      </Panel>
    );
  }

  return (
    <div className="grid gap-4">
      <div className="flex items-center justify-between text-xs text-slate-400 tabular-nums">
        <span>
          Retenção em ring buffer: {points.length} / {retentionCap} amostras (intervalo de 5s)
        </span>
        <span>
          Última amostra: {new Date(points[points.length - 1].timestamp).toLocaleTimeString()}
        </span>
      </div>

      <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
        <SparklineCard
          title="CPU do Sistema"
          unit="%"
          values={points.map((p) => p.cpuUsagePercent)}
          strokeClass="stroke-sky-400"
          formatValue={(v) => v.toFixed(1)}
        />
        <SparklineCard
          title="RSS do Processo"
          unit="MB"
          values={points.map((p) =>
            p.processRssBytes !== null ? p.processRssBytes / (1024 * 1024) : null,
          )}
          strokeClass="stroke-violet-400"
          formatValue={(v) => v.toFixed(1)}
        />
        <SparklineCard
          title="Temperatura CPU"
          unit="°C"
          values={points.map((p) => p.cpuTemperatureCelsius)}
          strokeClass="stroke-amber-400"
          formatValue={(v) => v.toFixed(1)}
        />
        <SparklineCard
          title="Latência Média HTTP"
          unit="ms"
          values={points.map((p) => p.httpAvgLatencyMs)}
          strokeClass="stroke-emerald-400"
          formatValue={(v) => v.toFixed(1)}
        />
        <SparklineCard
          title="Throughput HTTP"
          unit="req/s"
          values={points.map((p) => p.httpRequestsPerSec)}
          strokeClass="stroke-cyan-400"
          formatValue={(v) => v.toFixed(2)}
        />
        <SparklineCard
          title="Profundidade da Fila"
          unit="itens"
          values={points.map((p) => p.queueDepth)}
          strokeClass="stroke-rose-400"
          formatValue={(v) => String(Math.round(v))}
        />
      </div>
    </div>
  );
}
