import { api } from "../../lib/api";
import type {
  CloudflareDnsResponse,
  ContainerAction,
  ContainerControlResponse,
  ContainerLogsResponse,
  DnsSyncOutcome,
  HostAdminAuditEntry,
  HostAdminOverview,
  HostContainersResponse,
  HostDiskResponse,
  HostNetworkResponse,
  HostStatusResponse,
} from "../../types/hostAdmin";

export const hostAdminKeys = {
  overview: ["/host-admin/overview"] as const,
  status: ["/host-admin/status"] as const,
  network: ["/host-admin/network"] as const,
  disk: ["/host-admin/disk"] as const,
  containers: ["/host-admin/containers"] as const,
  dns: ["/host-admin/dns"] as const,
  audit: ["/host-admin/audit"] as const,
  logs: (container: string, tail = 30) => ["/host-admin/logs", container, tail] as const,
};

export function fetchHostAdminOverview(signal?: AbortSignal) {
  return api<HostAdminOverview>("/host-admin/overview", "GET", undefined, { signal });
}

export function fetchHostStatus(signal?: AbortSignal) {
  return api<HostStatusResponse>("/host-admin/status", "GET", undefined, { signal });
}

export function fetchHostNetwork(signal?: AbortSignal) {
  return api<HostNetworkResponse>("/host-admin/network", "GET", undefined, { signal });
}

export function fetchHostDisk(signal?: AbortSignal) {
  return api<HostDiskResponse>("/host-admin/disk", "GET", undefined, { signal });
}

export function fetchHostContainers(signal?: AbortSignal) {
  return api<HostContainersResponse>("/host-admin/containers", "GET", undefined, { signal });
}

export function fetchContainerLogs(container: string, tail = 30, signal?: AbortSignal) {
  return api<ContainerLogsResponse>(
    `/host-admin/containers/${encodeURIComponent(container)}/logs?tail=${tail}`,
    "GET",
    undefined,
    { signal },
  );
}

export function controlHostContainer(container: string, action: ContainerAction) {
  return api<ContainerControlResponse>(
    `/host-admin/containers/${encodeURIComponent(container)}/control`,
    "POST",
    { action, confirmed: true },
  );
}

export function fetchCloudflareDns(signal?: AbortSignal) {
  return api<CloudflareDnsResponse>("/host-admin/dns", "GET", undefined, { signal });
}

export function triggerDnsSync() {
  return api<DnsSyncOutcome>("/host-admin/dns/sync", "POST", { confirmed: true });
}

export function fetchHostAdminAudit(limit = 20, signal?: AbortSignal) {
  return api<HostAdminAuditEntry[]>(`/host-admin/audit?limit=${limit}`, "GET", undefined, {
    signal,
  });
}
