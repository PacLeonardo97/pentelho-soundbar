export type MetricScope = "host" | "container" | "unknown";
export type ContainerAction = "start" | "stop" | "restart";
export type DnsSyncResultKind = "success" | "error" | "pending" | "unknown";

export interface TeamSpeakPanelStatus {
  enabled: boolean;
  configured: boolean;
  connected: boolean;
  channelId: string | null;
  messageId: string | null;
  onlineUsers: number;
  channelCount: number;
  lastError: string | null;
}

export interface HostAdminOverview {
  enabled: boolean;
  runningInDocker: boolean;
  dockerAvailable: boolean;
  allowedContainers: string[];
  cloudflareConfigured: boolean;
  n8nConfigured: boolean;
  teamspeakPanel: TeamSpeakPanelStatus;
}

export interface HostStatusResponse {
  scope: MetricScope;
  cpuPercent: number | null;
  cpuDisplay: string;
  memoryUsedBytes: number;
  memoryTotalBytes: number;
  memoryDisplay: string;
  temperatureCelsius: number | null;
  temperatureDisplay: string;
  uptimeSeconds: number;
  uptimeDisplay: string;
  dockerAvailable: boolean;
  containersRunning: number;
  containersTotal: number;
  containersSummary: string;
}

export interface NetworkAddressEntry {
  name: string;
  family: string;
  address: string;
}

export interface HostNetworkResponse {
  scope: MetricScope;
  hostname: string;
  addresses: NetworkAddressEntry[];
  gateway: string;
}

export interface DiskEntry {
  filesystem: string;
  totalKib: number;
  usedKib: number;
  availableKib: number;
  percent: string;
  mount: string;
}

export interface HostDiskResponse {
  scope: MetricScope;
  entries: DiskEntry[];
}

export interface ContainerEntry {
  name: string;
  state: string;
  status: string;
  allowed: boolean;
  protected: boolean;
}

export interface HostContainersResponse {
  available: boolean;
  running: number;
  total: number;
  summary: string;
  entries: ContainerEntry[];
}

export interface ContainerLogsResponse {
  container: string;
  tail: number;
  logs: string;
  truncated: boolean;
}

export interface ContainerControlResponse {
  container: string;
  action: ContainerAction;
  ok: boolean;
  message: string;
  requestId: string;
}

export interface CloudflareZone {
  id: string;
  name: string;
  status: string;
}

export interface CloudflareDnsRecord {
  type: string;
  name: string;
  content: string;
  ttl: number;
  proxiable?: boolean;
  proxied?: boolean;
  priority?: number;
}

export interface CloudflareDnsResponse {
  zone: CloudflareZone;
  records: CloudflareDnsRecord[];
}

export interface DnsSyncOutcome {
  requestId: string;
  kind: DnsSyncResultKind;
  description: string;
  updated?: boolean;
  ipv6?: string;
  httpStatus?: number;
}

export interface HostAdminAuditEntry {
  id: number;
  requestId: string;
  source: string;
  actor: string;
  guildId: string | null;
  action: string;
  target: string | null;
  outcome: string;
  detail: string | null;
  createdAt: string;
}
