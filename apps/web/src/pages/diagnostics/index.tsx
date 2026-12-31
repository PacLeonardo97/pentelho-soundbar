import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Download, RefreshCw } from "lucide-react";
import { useState } from "react";

import { HostAdminPanel } from "../../components/diagnostics/HostAdminPanel";
import { MetricsHistoryChart } from "../../components/diagnostics/MetricsHistoryChart";
import { ResourceCards } from "../../components/diagnostics/ResourceCards";
import { StructuredLogsPanel } from "../../components/diagnostics/StructuredLogsPanel";
import { SubsystemHealthGrid } from "../../components/diagnostics/SubsystemHealthGrid";
import {
  Alert,
  Button,
  PageHeader,
  Panel,
  StatusBadge,
  type StatusBadgeTone,
  type TabItem,
  Tabs,
} from "../../components/ui";
import {
  diagnosticsKeys,
  downloadSanitizedDiagnostics,
  fetchDiagnosticsHistory,
  fetchDiagnosticsLogs,
  fetchDiagnosticsSnapshot,
} from "../../features/diagnostics/api";
import type {
  DiagnosticsLogsFilter,
  DiagnosticsSnapshot,
  SubsystemHealthStatus,
} from "../../types/diagnostics";

type DiagnosticsTab = "overview" | "subsystems" | "host" | "history" | "logs";

const overallBanner: Record<SubsystemHealthStatus, { label: string; tone: StatusBadgeTone }> = {
  healthy: {
    label: "Sistema operacional",
    tone: "success",
  },
  degraded: {
    label: "Operando em estado degradado",
    tone: "warning",
  },
  unavailable: {
    label: "Subsistema crítico indisponível",
    tone: "danger",
  },
  disabled: {
    label: "Parcialmente desativado",
    tone: "neutral",
  },
};

function DiagnosticsStatusBanner({ snapshot }: { snapshot: DiagnosticsSnapshot }) {
  const banner = overallBanner[snapshot.overallStatus];

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[#293244] bg-[#101725] px-4 py-3 text-xs">
      <div className="flex flex-wrap items-center gap-3">
        <StatusBadge tone={banner.tone}>{banner.label}</StatusBadge>
        <span className="text-slate-400">
          v{snapshot.appVersion} · commit{" "}
          <code className="text-slate-200">{snapshot.buildGitSha.slice(0, 8)}</code>
        </span>
      </div>
      <span className="tabular-nums text-slate-400">
        Atualizado em {new Date(snapshot.generatedAt).toLocaleTimeString()}
      </span>
    </div>
  );
}

function DiagnosticsActionsBar({
  isFetching,
  exporting,
  onRefresh,
  onExport,
}: {
  isFetching: boolean;
  exporting: boolean;
  onRefresh: () => void;
  onExport: () => void;
}) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <a
        href="/api/diagnostics/metrics"
        target="_blank"
        rel="noreferrer"
        className="inline-flex items-center gap-1.5 rounded-lg border border-[#293244] bg-[#101725] px-3 py-2 text-xs font-medium text-slate-300 transition-colors hover:bg-[#1f2c46] hover:text-slate-50"
      >
        Prometheus
      </a>
      <a
        href="/api/diagnostics/otel"
        target="_blank"
        rel="noreferrer"
        className="inline-flex items-center gap-1.5 rounded-lg border border-[#293244] bg-[#101725] px-3 py-2 text-xs font-medium text-slate-300 transition-colors hover:bg-[#1f2c46] hover:text-slate-50"
      >
        OTLP JSON
      </a>
      <Button variant="secondary" onClick={onRefresh} disabled={isFetching}>
        <RefreshCw size={15} className={isFetching ? "motion-safe:animate-spin" : ""} />
        Atualizar
      </Button>
      <Button variant="primary" onClick={onExport} disabled={exporting}>
        <Download size={15} />
        {exporting ? "Exportando…" : "Exportar relatório sem senhas"}
      </Button>
    </div>
  );
}

function DiagnosticsTabContent({
  activeTab,
  snapshot,
  historyPoints,
  historyCap,
  logEntries,
  logCap,
  logFilters,
  onApplyLogFilters,
  onRefreshLogs,
  isFetchingLogs,
}: {
  activeTab: DiagnosticsTab;
  snapshot: DiagnosticsSnapshot | undefined;
  historyPoints: ReturnType<
    typeof useQuery<Awaited<ReturnType<typeof fetchDiagnosticsHistory>>>
  >["data"];
  historyCap: number;
  logEntries: ReturnType<typeof useQuery<Awaited<ReturnType<typeof fetchDiagnosticsLogs>>>>["data"];
  logCap: number;
  logFilters: DiagnosticsLogsFilter;
  onApplyLogFilters: (next: DiagnosticsLogsFilter) => void;
  onRefreshLogs: () => void;
  isFetchingLogs: boolean;
}) {
  if (activeTab === "host") {
    return (
      <div id="diag-panel-host">
        <HostAdminPanel />
      </div>
    );
  }

  if (activeTab === "history") {
    return (
      <div id="diag-panel-history">
        <MetricsHistoryChart points={historyPoints?.points ?? []} retentionCap={historyCap} />
      </div>
    );
  }

  if (activeTab === "logs") {
    return (
      <div id="diag-panel-logs">
        <StructuredLogsPanel
          entries={logEntries?.entries ?? []}
          retentionCap={logCap}
          filters={logFilters}
          onApplyFilters={onApplyLogFilters}
          onRefresh={onRefreshLogs}
          isFetching={isFetchingLogs}
        />
      </div>
    );
  }

  if (!snapshot) return null;

  if (activeTab === "subsystems") {
    return (
      <div id="diag-panel-subsystems">
        <SubsystemHealthGrid subsystems={snapshot.subsystems} workers={snapshot.workers} />
      </div>
    );
  }

  return (
    <div id="diag-panel-overview" className="grid gap-6">
      <ResourceCards system={snapshot.system} http={snapshot.http} websocket={snapshot.websocket} />
      <SubsystemHealthGrid subsystems={snapshot.subsystems} workers={snapshot.workers} />
    </div>
  );
}

export function Diagnostics() {
  const [activeTab, setActiveTab] = useState<DiagnosticsTab>("overview");
  const [logFilters, setLogFilters] = useState<DiagnosticsLogsFilter>({
    level: "ALL",
    category: "ALL",
    q: "",
    limit: 100,
  });
  const [exportError, setExportError] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);

  const snapshotQuery = useQuery({
    queryKey: diagnosticsKeys.snapshot,
    queryFn: ({ signal }) => fetchDiagnosticsSnapshot(signal),
    refetchInterval: 30_000,
    refetchIntervalInBackground: false,
    placeholderData: keepPreviousData,
  });

  const historyQuery = useQuery({
    queryKey: diagnosticsKeys.history,
    queryFn: ({ signal }) => fetchDiagnosticsHistory(120, signal),
    enabled: activeTab === "history" || activeTab === "overview",
    refetchInterval: 30_000,
    refetchIntervalInBackground: false,
    placeholderData: keepPreviousData,
  });

  const logsQuery = useQuery({
    queryKey: diagnosticsKeys.logs(logFilters),
    queryFn: ({ signal }) => fetchDiagnosticsLogs(logFilters, signal),
    enabled: activeTab === "logs",
    placeholderData: keepPreviousData,
  });

  const snapshot = snapshotQuery.data;
  const historyCount = historyQuery.data?.points.length ?? snapshot?.historyPointsRetained ?? 0;

  const tabs: TabItem<DiagnosticsTab>[] = [
    {
      value: "overview",
      label: "Visão Geral",
      id: "diag-tab-overview",
      panelId: "diag-panel-overview",
    },
    {
      value: "subsystems",
      label: `Subsistemas & Workers (${snapshot?.subsystems.length ?? 0})`,
      id: "diag-tab-subsystems",
      panelId: "diag-panel-subsystems",
    },
    {
      value: "host",
      label: "Host & Serviços",
      id: "diag-tab-host",
      panelId: "diag-panel-host",
    },
    {
      value: "history",
      label: `Histórico (${historyCount})`,
      id: "diag-tab-history",
      panelId: "diag-panel-history",
    },
    {
      value: "logs",
      label: `Logs Estruturados (${snapshot?.logsRetained ?? 0})`,
      id: "diag-tab-logs",
      panelId: "diag-panel-logs",
    },
  ];

  async function handleExport() {
    setExportError(null);
    setExporting(true);
    try {
      await downloadSanitizedDiagnostics();
    } catch (err) {
      setExportError(err instanceof Error ? err.message : "Erro ao exportar diagnóstico");
    } finally {
      setExporting(false);
    }
  }

  return (
    <div className="grid gap-6 py-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <PageHeader
          title="Diagnóstico do Sistema"
          description="Área técnica para acompanhar saúde do servidor, uso de recursos, serviços internos e registros em tempo real."
        />
        <DiagnosticsActionsBar
          isFetching={snapshotQuery.isFetching}
          exporting={exporting}
          onRefresh={() => void snapshotQuery.refetch()}
          onExport={() => void handleExport()}
        />
      </div>

      {exportError && <Alert tone="error">{exportError}</Alert>}
      {snapshotQuery.isError && (
        <Alert tone="error">
          Falha ao carregar diagnóstico do sistema. Verifique a conexão com o servidor e clique em
          Atualizar.
        </Alert>
      )}

      {snapshot && <DiagnosticsStatusBanner snapshot={snapshot} />}

      <Tabs
        items={tabs}
        value={activeTab}
        onChange={setActiveTab}
        label="Seções de diagnóstico do sistema"
      />

      {snapshotQuery.isPending && !snapshot ? (
        <Panel className="py-12 text-center text-sm text-slate-400">
          Coletando métricas do sistema...
        </Panel>
      ) : (
        <DiagnosticsTabContent
          activeTab={activeTab}
          snapshot={snapshot}
          historyPoints={historyQuery.data}
          historyCap={historyQuery.data?.retentionCap ?? 120}
          logEntries={logsQuery.data}
          logCap={logsQuery.data?.retentionCap ?? 200}
          logFilters={logFilters}
          onApplyLogFilters={setLogFilters}
          onRefreshLogs={() => void logsQuery.refetch()}
          isFetchingLogs={logsQuery.isFetching}
        />
      )}
    </div>
  );
}
