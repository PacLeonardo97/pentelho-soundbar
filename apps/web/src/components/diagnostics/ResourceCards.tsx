import { Clock, Cpu, Database, HardDrive, MemoryStick, Network, Thermometer } from "lucide-react";

import type {
  HttpTelemetrySnapshot,
  MeasurementSource,
  MetricValue,
  SystemResourceSnapshot,
  WsTelemetrySnapshot,
} from "../../types/diagnostics";
import { Panel, SectionHeading } from "../ui";

function formatBytes(bytes: number | null): string {
  if (bytes === null || !Number.isFinite(bytes)) return "—";
  if (bytes < 1024) return `${bytes} B`;

  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let idx = 0;

  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }

  return `${value.toFixed(1)} ${units[idx]}`;
}

function formatRate(bytesPerSec: number | null): string {
  if (bytesPerSec === null || !Number.isFinite(bytesPerSec)) return "—";

  return `${formatBytes(bytesPerSec)}/s`;
}

function formatUptime(seconds: number | null): string {
  if (seconds === null) return "—";

  const d = Math.floor(seconds / 86_400);
  const h = Math.floor((seconds % 86_400) / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = seconds % 60;
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${m}m ${s}s`;

  return `${m}m ${s}s`;
}

const sourceBadge: Record<MeasurementSource, { label: string; cls: string }> = {
  measured: {
    label: "Medido",
    cls: "border-emerald-500/30 bg-emerald-500/10 text-emerald-300",
  },
  estimated: {
    label: "Estimado",
    cls: "border-amber-500/30 bg-amber-500/10 text-amber-300",
  },
  unavailable: {
    label: "Indisponível",
    cls: "border-slate-500/30 bg-slate-500/10 text-slate-400",
  },
};

function ProvenanceBadge({ metric }: { metric: MetricValue<number> }) {
  const badge = sourceBadge[metric.source];

  return (
    <span
      title={metric.note}
      className={`inline-flex items-center rounded-full border px-2 py-0.5 text-[11px] font-medium ${badge.cls}`}
    >
      {badge.label}
    </span>
  );
}

interface ResourceCardsProps {
  system: SystemResourceSnapshot;
  http: HttpTelemetrySnapshot;
  websocket: WsTelemetrySnapshot;
}

export function ResourceCards({ system, http, websocket }: ResourceCardsProps) {
  return (
    <div className="grid gap-4">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <Panel className="grid gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="flex items-center gap-2 text-xs uppercase tracking-wider text-slate-400">
              <Cpu size={14} /> CPU
            </span>
            <ProvenanceBadge metric={system.cpuUsagePercent} />
          </div>
          <div className="text-2xl font-semibold tabular-nums text-slate-50">
            {system.cpuUsagePercent.value !== null
              ? `${system.cpuUsagePercent.value.toFixed(1)}%`
              : "—"}
          </div>
          <div className="truncate text-xs text-slate-400" title={system.cpuModel}>
            {system.cpuCores} núcleos · {system.arch} ({system.os})
          </div>
          <div className="text-xs tabular-nums text-slate-500">
            Load 1m:{" "}
            {system.loadAverage1m.value !== null
              ? system.loadAverage1m.value.toFixed(2)
              : "Indisponível"}
          </div>
        </Panel>

        <Panel className="grid gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="flex items-center gap-2 text-xs uppercase tracking-wider text-slate-400">
              <MemoryStick size={14} /> Memória RAM
            </span>
            <ProvenanceBadge
              metric={
                system.memoryUsedBytes.source === "measured"
                  ? system.memoryUsedBytes
                  : system.memoryTotalBytes
              }
            />
          </div>
          <div className="text-2xl font-semibold tabular-nums text-slate-50">
            {system.memoryUsedBytes.value !== null
              ? formatBytes(system.memoryUsedBytes.value)
              : formatBytes(system.memoryTotalBytes.value)}
          </div>
          <div className="text-xs tabular-nums text-slate-400">
            Total: {formatBytes(system.memoryTotalBytes.value)} · Disp.:{" "}
            {formatBytes(system.memoryAvailableBytes.value)}
          </div>
          <div className="text-xs tabular-nums text-slate-500">
            RSS processo: {formatBytes(system.processRssBytes.value)} · Threads:{" "}
            {system.processThreads.value ?? "—"}
          </div>
        </Panel>

        <Panel className="grid gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="flex items-center gap-2 text-xs uppercase tracking-wider text-slate-400">
              <Thermometer size={14} /> Temperatura CPU
            </span>
            <ProvenanceBadge metric={system.cpuTemperatureCelsius} />
          </div>
          <div className="text-2xl font-semibold tabular-nums text-slate-50">
            {system.cpuTemperatureCelsius.value !== null
              ? `${system.cpuTemperatureCelsius.value.toFixed(1)} °C`
              : "—"}
          </div>
          <div className="text-xs text-slate-400">
            {system.cpuTemperatureCelsius.note ?? "Sensor térmico ativo (Raspberry Pi / Linux)"}
          </div>
        </Panel>

        <Panel className="grid gap-2">
          <div className="flex items-center justify-between gap-2">
            <span className="flex items-center gap-2 text-xs uppercase tracking-wider text-slate-400">
              <Clock size={14} /> Uptime & Armazenamento
            </span>
            <ProvenanceBadge metric={system.uptimeSeconds} />
          </div>
          <div className="text-2xl font-semibold tabular-nums text-slate-50">
            {formatUptime(system.uptimeSeconds.value)}
          </div>
          <div className="flex items-center gap-3 text-xs tabular-nums text-slate-400">
            <span className="flex items-center gap-1">
              <Database size={12} /> SQLite: {formatBytes(system.databaseBytes.value)}
            </span>
            <span className="flex items-center gap-1">
              <HardDrive size={12} /> Dados: {formatBytes(system.dataDirBytes.value)}
            </span>
          </div>
        </Panel>
      </div>

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
        <Panel className="grid gap-2">
          <SectionHeading title="Rede">
            <span className="flex items-center gap-2">
              <Network size={14} className="text-slate-400" />
              <ProvenanceBadge metric={system.network.rxBytesTotal} />
            </span>
          </SectionHeading>
          <div className="grid grid-cols-2 gap-3 text-sm tabular-nums">
            <div>
              <div className="text-xs text-slate-400">Download (RX)</div>
              <div className="font-semibold text-slate-100">
                {formatRate(system.network.rxBytesPerSec.value)}
              </div>
              <div className="text-xs text-slate-500">
                Total: {formatBytes(system.network.rxBytesTotal.value)}
              </div>
            </div>
            <div>
              <div className="text-xs text-slate-400">Upload (TX)</div>
              <div className="font-semibold text-slate-100">
                {formatRate(system.network.txBytesPerSec.value)}
              </div>
              <div className="text-xs text-slate-500">
                Total: {formatBytes(system.network.txBytesTotal.value)}
              </div>
            </div>
          </div>
          <div className="text-xs text-slate-500">
            {system.network.interfaces.length > 0
              ? `Interfaces: ${system.network.interfaces.join(", ")}`
              : (system.network.rxBytesTotal.note ?? "Sem interfaces monitoradas")}
          </div>
        </Panel>

        <Panel className="grid gap-2">
          <SectionHeading title="Telemetria REST">
            <span className="rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-300">
              Medido
            </span>
          </SectionHeading>
          <div className="grid grid-cols-3 gap-2 text-sm tabular-nums">
            <div>
              <div className="text-xs text-slate-400">Total</div>
              <div className="font-semibold text-slate-100">{http.totalRequests}</div>
            </div>
            <div>
              <div className="text-xs text-slate-400">Média / p95</div>
              <div className="font-semibold text-slate-100">
                {http.avgLatencyMs.toFixed(1)} / {http.p95LatencyMs.toFixed(1)} ms
              </div>
            </div>
            <div>
              <div className="text-xs text-slate-400">Req/s</div>
              <div className="font-semibold text-slate-100">{http.requestsPerSec.toFixed(2)}</div>
            </div>
          </div>
          <div className="text-xs tabular-nums text-slate-500">
            Em andamento: {http.inFlight} · Erros 4xx: {http.error4xx} · Erros 5xx: {http.error5xx}
          </div>
        </Panel>

        <Panel className="grid gap-2">
          <SectionHeading title="Telemetria WebSocket">
            <span className="rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2 py-0.5 text-[11px] font-medium text-emerald-300">
              Medido
            </span>
          </SectionHeading>
          <div className="grid grid-cols-3 gap-2 text-sm tabular-nums">
            <div>
              <div className="text-xs text-slate-400">Ativos</div>
              <div className="font-semibold text-slate-100">{websocket.activeClients}</div>
            </div>
            <div>
              <div className="text-xs text-slate-400">Conexões</div>
              <div className="font-semibold text-slate-100">{websocket.totalConnections}</div>
            </div>
            <div>
              <div className="text-xs text-slate-400">Mensagens</div>
              <div className="font-semibold text-slate-100">{websocket.messagesSent}</div>
            </div>
          </div>
          <div className="text-xs tabular-nums text-slate-500">
            Descartes por lag: {websocket.laggedDrops}
          </div>
        </Panel>
      </div>
    </div>
  );
}
