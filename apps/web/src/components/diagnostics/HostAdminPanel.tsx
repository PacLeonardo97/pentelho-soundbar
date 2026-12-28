import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Play, RefreshCw, RotateCw, Square, Terminal } from "lucide-react";
import { useState } from "react";

import {
  controlHostContainer,
  fetchCloudflareDns,
  fetchContainerLogs,
  fetchHostAdminAudit,
  fetchHostAdminOverview,
  fetchHostContainers,
  fetchHostDisk,
  fetchHostNetwork,
  fetchHostStatus,
  hostAdminKeys,
  triggerDnsSync,
} from "../../features/host-admin/api";
import type {
  CloudflareDnsResponse,
  ContainerAction,
  ContainerEntry,
  ContainerLogsResponse,
  HostAdminAuditEntry,
  HostAdminOverview,
  HostContainersResponse,
  HostDiskResponse,
  HostNetworkResponse,
  HostStatusResponse,
} from "../../types/hostAdmin";
import { Alert, Button, ConfirmDialog, Empty, Panel, SectionHeading, StatusBadge } from "../ui";

const ACTION_LABELS: Record<ContainerAction, string> = {
  start: "Iniciar",
  stop: "Parar",
  restart: "Reiniciar",
};

function formatGiBFromKib(kib: number) {
  return `${(kib / 1_048_576).toFixed(1)} GiB`;
}

function panelBadgeLabel(panel: HostAdminOverview["teamspeakPanel"]) {
  if (!panel.enabled) return { tone: "neutral" as const, label: "Painel TeamSpeak desativado" };
  if (panel.connected) {
    return {
      tone: "success" as const,
      label: `Painel TeamSpeak (${panel.onlineUsers} online)`,
    };
  }

  return { tone: "warning" as const, label: "Painel TeamSpeak reconectando" };
}

function HostOverviewPanel({
  overview,
  status,
}: {
  overview: HostAdminOverview;
  status: HostStatusResponse | undefined;
}) {
  const tsBadge = panelBadgeLabel(overview.teamspeakPanel);

  return (
    <Panel className="grid gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionHeading
          title="Resumo da Integração do Host"
          description="Comandos administrativos disponíveis sob o mesmo prefixo configurado do bot no Discord."
        />
        <div className="flex flex-wrap items-center gap-2">
          <StatusBadge tone={overview.dockerAvailable ? "success" : "warning"}>
            {overview.dockerAvailable
              ? "Docker disponível"
              : overview.runningInDocker
                ? "Docker indisponível"
                : "Docker indisponível (fora de container)"}
          </StatusBadge>
          <StatusBadge tone={tsBadge.tone}>{tsBadge.label}</StatusBadge>
        </div>
      </div>

      {!overview.dockerAvailable && (
        <Alert tone="error">
          {overview.runningInDocker
            ? "O socket Docker não está acessível neste container. Os demais comandos continuam funcionando normalmente."
            : "Executando fora de container Docker: os comandos de containers (containers, logs, start, stop, restart) ficam desativados, mas todo o restante funciona normalmente."}
        </Alert>
      )}

      {status && (
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <div className="rounded-lg border border-[#293244] bg-[#101725] p-3">
            <div className="text-xs text-slate-400">CPU ({status.scope})</div>
            <div className="mt-1 text-lg font-semibold text-slate-100">{status.cpuDisplay}</div>
          </div>
          <div className="rounded-lg border border-[#293244] bg-[#101725] p-3">
            <div className="text-xs text-slate-400">RAM (inclui cache)</div>
            <div className="mt-1 text-lg font-semibold text-slate-100">{status.memoryDisplay}</div>
          </div>
          <div className="rounded-lg border border-[#293244] bg-[#101725] p-3">
            <div className="text-xs text-slate-400">Temperatura</div>
            <div className="mt-1 text-lg font-semibold text-slate-100">
              {status.temperatureDisplay}
            </div>
          </div>
          <div className="rounded-lg border border-[#293244] bg-[#101725] p-3">
            <div className="text-xs text-slate-400">Uptime</div>
            <div className="mt-1 text-lg font-semibold text-slate-100">{status.uptimeDisplay}</div>
          </div>
        </div>
      )}
    </Panel>
  );
}

function NetworkAndDiskPanels({
  network,
  disk,
}: {
  network: HostNetworkResponse | undefined;
  disk: HostDiskResponse | undefined;
}) {
  return (
    <div className="grid gap-6 lg:grid-cols-2">
      <Panel className="grid gap-3">
        <SectionHeading
          title="Rede do Host"
          description={
            network
              ? `Host: ${network.hostname} · Gateway IPv4: ${network.gateway}`
              : "Interfaces IPv4 e IPv6."
          }
        />
        {!network?.addresses.length ? (
          <Empty>Nenhuma interface listada no momento.</Empty>
        ) : (
          <ul className="divide-y divide-[#293244] text-sm">
            {network.addresses.map((addr) => (
              <li
                key={`${addr.name}-${addr.family}-${addr.address}`}
                className="flex items-center justify-between gap-2 py-2"
              >
                <span className="font-medium text-slate-200">
                  {addr.name} ({addr.family})
                </span>
                <code className="text-xs text-slate-300">{addr.address}</code>
              </li>
            ))}
          </ul>
        )}
      </Panel>

      <Panel className="grid gap-3">
        <SectionHeading title="Discos e Partições" description="Uso de armazenamento atual." />
        {!disk?.entries.length ? (
          <Empty>Nenhuma partição disponível no momento.</Empty>
        ) : (
          <ul className="divide-y divide-[#293244] text-sm">
            {disk.entries.slice(0, 12).map((entry) => (
              <li
                key={`${entry.mount}-${entry.filesystem}`}
                className="flex flex-wrap items-center justify-between gap-2 py-2"
              >
                <div className="min-w-0">
                  <div className="truncate font-medium text-slate-200">{entry.mount}</div>
                  <div className="truncate text-xs text-slate-400">{entry.filesystem}</div>
                </div>
                <div className="text-right text-xs text-slate-300">
                  <div className="font-semibold">{entry.percent}</div>
                  <div>
                    {formatGiBFromKib(entry.usedKib)} / {formatGiBFromKib(entry.totalKib)}
                  </div>
                </div>
              </li>
            ))}
          </ul>
        )}
      </Panel>
    </div>
  );
}

function ContainerRowActions({
  entry,
  onLogs,
  onControl,
}: {
  entry: ContainerEntry;
  onLogs: (name: string) => void;
  onControl: (name: string, action: ContainerAction) => void;
}) {
  if (!entry.allowed) {
    return <span className="text-xs text-slate-500">Somente leitura</span>;
  }

  const protectedTitle = entry.protected
    ? "Container protegido contra desligamento remoto."
    : undefined;

  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <Button
        variant="secondary"
        onClick={() => onLogs(entry.name)}
        aria-label={`Ver logs de ${entry.name}`}
      >
        <Terminal size={14} />
        Logs
      </Button>
      <Button
        variant="secondary"
        onClick={() => onControl(entry.name, "start")}
        aria-label={`Iniciar ${entry.name}`}
      >
        <Play size={14} />
        Iniciar
      </Button>
      <Button
        variant="secondary"
        disabled={entry.protected}
        title={protectedTitle}
        onClick={() => onControl(entry.name, "restart")}
        aria-label={`Reiniciar ${entry.name}`}
      >
        <RotateCw size={14} />
        Reiniciar
      </Button>
      <Button
        variant="danger"
        disabled={entry.protected}
        title={protectedTitle}
        onClick={() => onControl(entry.name, "stop")}
        aria-label={`Parar ${entry.name}`}
      >
        <Square size={14} />
        Parar
      </Button>
    </div>
  );
}

function ContainersPanel({
  dockerAvailable,
  containers,
  isFetchingContainers,
  onRefreshContainers,
  selectedLogsContainer,
  logs,
  logsPending,
  logsError,
  onSelectLogs,
  onRequestControl,
}: {
  dockerAvailable: boolean;
  containers: HostContainersResponse | undefined;
  isFetchingContainers: boolean;
  onRefreshContainers: () => void;
  selectedLogsContainer: string | null;
  logs: ContainerLogsResponse | undefined;
  logsPending: boolean;
  logsError: boolean;
  onSelectLogs: (name: string | null) => void;
  onRequestControl: (name: string, action: ContainerAction) => void;
}) {
  const logsText = logsPending
    ? "Carregando logs..."
    : logsError
      ? "Não foi possível carregar os logs deste container."
      : (logs?.logs ?? "Sem logs.");

  return (
    <Panel className="grid gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <SectionHeading
          title="Containers Docker"
          description={
            containers?.summary ??
            "Apenas containers presentes em ALLOWED_CONTAINERS permitem logs e controle."
          }
        />
        <Button
          variant="secondary"
          onClick={onRefreshContainers}
          disabled={!dockerAvailable || isFetchingContainers}
        >
          Atualizar
        </Button>
      </div>

      {!containers?.entries.length ? (
        <Empty>Nenhum container listado. Verifique se a aplicação está rodando em Docker.</Empty>
      ) : (
        <ul className="divide-y divide-[#293244]">
          {containers.entries.map((entry) => (
            <li key={entry.name} className="flex flex-wrap items-center justify-between gap-3 py-3">
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <strong className="text-sm text-slate-100">{entry.name}</strong>
                  <StatusBadge tone={entry.state === "running" ? "success" : "neutral"}>
                    {entry.state}
                  </StatusBadge>
                  {entry.protected && <StatusBadge tone="warning">Protegido</StatusBadge>}
                </div>
                <div className="text-xs text-slate-400">{entry.status}</div>
              </div>
              <ContainerRowActions
                entry={entry}
                onLogs={(name) => onSelectLogs(name)}
                onControl={onRequestControl}
              />
            </li>
          ))}
        </ul>
      )}

      {selectedLogsContainer && (
        <div className="grid gap-2 rounded-lg border border-[#293244] bg-[#0c1220] p-3">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-semibold text-slate-200">
              Logs recentes: {selectedLogsContainer}
            </span>
            <Button variant="subtle" onClick={() => onSelectLogs(null)}>
              Fechar logs
            </Button>
          </div>
          <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words text-xs text-slate-300">
            {logsText}
          </pre>
        </div>
      )}
    </Panel>
  );
}

function DnsPanel({
  overview,
  dns,
  dnsPending,
  dnsSyncPending,
  onRequestDnsSync,
}: {
  overview: HostAdminOverview;
  dns: CloudflareDnsResponse | undefined;
  dnsPending: boolean;
  dnsSyncPending: boolean;
  onRequestDnsSync: () => void;
}) {
  return (
    <Panel className="grid gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SectionHeading
          title="Cloudflare DNS & n8n Sync"
          description="Consulta somente leitura da zona e sincronização autenticada via webhook."
        />
        {overview.n8nConfigured && (
          <Button variant="primary" disabled={dnsSyncPending} onClick={onRequestDnsSync}>
            <RefreshCw size={14} className={dnsSyncPending ? "motion-safe:animate-spin" : ""} />
            Sincronizar DNS
          </Button>
        )}
      </div>
      {!overview.cloudflareConfigured ? (
        <p className="text-sm text-slate-400">
          Configure <code>CLOUDFLARE_API_TOKEN</code> e <code>CLOUDFLARE_ZONE_ID</code> para exibir
          os registros DNS.
        </p>
      ) : dnsPending ? (
        <p className="text-sm text-slate-400">Consultando Cloudflare...</p>
      ) : dns ? (
        <div className="grid gap-2 text-xs">
          <div className="text-slate-300">
            Zona: <strong>{dns.zone.name}</strong> ({dns.zone.status}) · {dns.records.length}{" "}
            registros
          </div>
          <ul className="max-h-60 divide-y divide-[#293244] overflow-auto">
            {dns.records.slice(0, 30).map((rec, idx) => (
              <li key={`${rec.type}-${rec.name}-${idx}`} className="py-1.5">
                <span className="font-semibold text-indigo-300">{rec.type}</span>{" "}
                <span className="text-slate-200">{rec.name}</span> →{" "}
                <code className="text-slate-400">{rec.content}</code>
              </li>
            ))}
          </ul>
        </div>
      ) : (
        <p className="text-sm text-rose-300">Falha ao consultar a Cloudflare.</p>
      )}
    </Panel>
  );
}

function AuditPanel({ entries }: { entries: HostAdminAuditEntry[] }) {
  if (!entries.length) return null;

  return (
    <Panel className="grid gap-3">
      <SectionHeading
        title="Auditoria recente"
        description="Registro persistente de ações administrativas executadas via Discord e Web."
      />
      <ul className="divide-y divide-[#293244] text-xs">
        {entries.map((entry) => (
          <li key={entry.id} className="flex flex-wrap items-center justify-between gap-2 py-2">
            <div className="text-slate-200">
              <strong>{entry.action}</strong>
              {entry.target ? ` (${entry.target})` : ""} · {entry.source} · {entry.actor}
            </div>
            <div className="flex items-center gap-2">
              <StatusBadge tone={entry.outcome === "success" ? "success" : "warning"}>
                {entry.outcome}
              </StatusBadge>
              <span className="text-slate-500">{new Date(entry.createdAt).toLocaleString()}</span>
            </div>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

export function HostAdminPanel() {
  const queryClient = useQueryClient();
  const [selectedLogsContainer, setSelectedLogsContainer] = useState<string | null>(null);
  const [pendingAction, setPendingAction] = useState<{
    container: string;
    action: ContainerAction;
  } | null>(null);
  const [confirmDnsSync, setConfirmDnsSync] = useState(false);
  const [feedback, setFeedback] = useState<{ tone: "success" | "error"; text: string } | null>(
    null,
  );

  const overviewQuery = useQuery({
    queryKey: hostAdminKeys.overview,
    queryFn: ({ signal }) => fetchHostAdminOverview(signal),
  });

  const overview = overviewQuery.data;
  const enabled = Boolean(overview?.enabled);
  const dockerReady = Boolean(overview?.enabled && overview.runningInDocker);

  const statusQuery = useQuery({
    queryKey: hostAdminKeys.status,
    queryFn: ({ signal }) => fetchHostStatus(signal),
    enabled,
  });
  const networkQuery = useQuery({
    queryKey: hostAdminKeys.network,
    queryFn: ({ signal }) => fetchHostNetwork(signal),
    enabled,
  });
  const diskQuery = useQuery({
    queryKey: hostAdminKeys.disk,
    queryFn: ({ signal }) => fetchHostDisk(signal),
    enabled,
  });
  const containersQuery = useQuery({
    queryKey: hostAdminKeys.containers,
    queryFn: ({ signal }) => fetchHostContainers(signal),
    enabled: dockerReady,
  });
  const dnsQuery = useQuery({
    queryKey: hostAdminKeys.dns,
    queryFn: ({ signal }) => fetchCloudflareDns(signal),
    enabled: Boolean(enabled && overview?.cloudflareConfigured),
  });
  const auditQuery = useQuery({
    queryKey: hostAdminKeys.audit,
    queryFn: ({ signal }) => fetchHostAdminAudit(20, signal),
    enabled,
  });
  const logsQuery = useQuery({
    queryKey: hostAdminKeys.logs(selectedLogsContainer ?? "", 30),
    queryFn: ({ signal }) => fetchContainerLogs(selectedLogsContainer ?? "", 30, signal),
    enabled: Boolean(dockerReady && selectedLogsContainer),
  });

  const controlMutation = useMutation({
    mutationFn: ({ container, action }: { container: string; action: ContainerAction }) =>
      controlHostContainer(container, action),
    onSuccess: (resp) => {
      setPendingAction(null);
      setFeedback({ tone: "success", text: resp.message });
      void queryClient.invalidateQueries({ queryKey: hostAdminKeys.containers });
      void queryClient.invalidateQueries({ queryKey: hostAdminKeys.audit });
    },
    onError: (err) => {
      setFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : "Falha ao executar operação no container.",
      });
    },
  });

  const dnsSyncMutation = useMutation({
    mutationFn: () => triggerDnsSync(),
    onSuccess: (outcome) => {
      setConfirmDnsSync(false);
      setFeedback({
        tone: outcome.kind === "success" ? "success" : "error",
        text: `DNS Sync (${outcome.requestId.slice(0, 8)}): ${outcome.description}`,
      });
      void queryClient.invalidateQueries({ queryKey: hostAdminKeys.audit });
      void queryClient.invalidateQueries({ queryKey: hostAdminKeys.dns });
    },
    onError: (err) => {
      setConfirmDnsSync(false);
      setFeedback({
        tone: "error",
        text: err instanceof Error ? err.message : "Falha ao acionar sincronização DNS.",
      });
    },
  });

  if (overviewQuery.isPending) {
    return (
      <Panel className="py-10 text-center text-sm text-slate-400">
        Verificando configuração da administração do host...
      </Panel>
    );
  }

  if (overviewQuery.isError || !overview) {
    return (
      <Alert tone="error">
        Não foi possível consultar a administração do host. Confirme que você está autenticado como
        administrador.
      </Alert>
    );
  }

  if (!overview.enabled) {
    return (
      <Panel className="grid gap-3">
        <SectionHeading
          title="Administração do Host (Desativada)"
          description="Este módulo permanece desativado por padrão."
        />
        <p className="text-sm text-slate-300">
          Para habilitar os comandos administrativos no Discord e este painel, configure{" "}
          <code>HOST_ADMIN_ENABLED=true</code>.
        </p>
      </Panel>
    );
  }

  return (
    <div className="grid gap-6">
      {feedback && <Alert tone={feedback.tone}>{feedback.text}</Alert>}

      <HostOverviewPanel overview={overview} status={statusQuery.data} />
      <NetworkAndDiskPanels network={networkQuery.data} disk={diskQuery.data} />
      <ContainersPanel
        dockerAvailable={Boolean(overview.dockerAvailable)}
        containers={containersQuery.data}
        isFetchingContainers={containersQuery.isFetching}
        onRefreshContainers={() => void containersQuery.refetch()}
        selectedLogsContainer={selectedLogsContainer}
        logs={logsQuery.data}
        logsPending={logsQuery.isPending}
        logsError={logsQuery.isError}
        onSelectLogs={setSelectedLogsContainer}
        onRequestControl={(container, action) => setPendingAction({ container, action })}
      />
      <DnsPanel
        overview={overview}
        dns={dnsQuery.data}
        dnsPending={dnsQuery.isPending}
        dnsSyncPending={dnsSyncMutation.isPending}
        onRequestDnsSync={() => setConfirmDnsSync(true)}
      />
      <AuditPanel entries={auditQuery.data ?? []} />

      <ConfirmDialog
        open={Boolean(pendingAction)}
        title={
          pendingAction
            ? `${ACTION_LABELS[pendingAction.action]} container ${pendingAction.container}?`
            : ""
        }
        description="Esta ação será registrada no log de auditoria."
        confirmLabel={pendingAction ? ACTION_LABELS[pendingAction.action] : "Confirmar"}
        variant={pendingAction?.action === "stop" ? "danger" : "default"}
        pending={controlMutation.isPending}
        onCancel={() => setPendingAction(null)}
        onConfirm={() => {
          if (pendingAction) {
            controlMutation.mutate(pendingAction);
          }
        }}
      />

      <ConfirmDialog
        open={confirmDnsSync}
        title="Executar sincronização DNS no n8n?"
        description="Envia uma única solicitação autenticada ao webhook n8n. Aguarde o intervalo mínimo de 30 segundos entre execuções."
        confirmLabel="Sincronizar"
        pending={dnsSyncMutation.isPending}
        onCancel={() => setConfirmDnsSync(false)}
        onConfirm={() => dnsSyncMutation.mutate()}
      />
    </div>
  );
}
