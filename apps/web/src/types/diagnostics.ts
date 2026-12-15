export type MeasurementSource = "measured" | "estimated" | "unavailable";

export interface MetricValue<T> {
  value: T | null;
  unit: string;
  source: MeasurementSource;
  note?: string;
}

export type SubsystemHealthStatus = "healthy" | "degraded" | "unavailable" | "disabled";

export interface SubsystemHealth {
  id: string;
  name: string;
  category: string;
  status: SubsystemHealthStatus;
  summary: string;
  latencyMs?: number;
  errorCount: number;
  details?: Record<string, unknown>;
  checkedAt: string;
}

export interface WorkerProcessInfo {
  id: string;
  name: string;
  kind: string;
  state: string;
  pid?: number;
  rssBytes?: number;
  restarts: number;
  source: MeasurementSource;
  detail?: string;
}

export interface NetworkMetricsSnapshot {
  rxBytesTotal: MetricValue<number>;
  txBytesTotal: MetricValue<number>;
  rxBytesPerSec: MetricValue<number>;
  txBytesPerSec: MetricValue<number>;
  interfaces: string[];
}

export interface SystemResourceSnapshot {
  os: string;
  arch: string;
  cpuModel: string;
  cpuCores: number;
  cpuUsagePercent: MetricValue<number>;
  loadAverage1m: MetricValue<number>;
  memoryTotalBytes: MetricValue<number>;
  memoryUsedBytes: MetricValue<number>;
  memoryAvailableBytes: MetricValue<number>;
  processRssBytes: MetricValue<number>;
  processThreads: MetricValue<number>;
  cpuTemperatureCelsius: MetricValue<number>;
  dataDirBytes: MetricValue<number>;
  databaseBytes: MetricValue<number>;
  uptimeSeconds: MetricValue<number>;
  network: NetworkMetricsSnapshot;
}

export interface HttpTelemetrySnapshot {
  totalRequests: number;
  inFlight: number;
  error4xx: number;
  error5xx: number;
  avgLatencyMs: number;
  p95LatencyMs: number;
  requestsPerSec: number;
}

export interface WsTelemetrySnapshot {
  activeClients: number;
  totalConnections: number;
  messagesSent: number;
  laggedDrops: number;
}

export interface MetricsHistoryPoint {
  timestamp: string;
  uptimeSeconds: number;
  cpuUsagePercent: number | null;
  memoryUsedBytes: number | null;
  processRssBytes: number | null;
  cpuTemperatureCelsius: number | null;
  httpRequestsPerSec: number;
  httpAvgLatencyMs: number;
  wsActiveClients: number;
  queueDepth: number;
  rxBytesPerSec: number | null;
  txBytesPerSec: number | null;
}

export interface StructuredLogEntry {
  id: number;
  timestamp: string;
  level: string;
  category: string;
  correlationId?: string;
  message: string;
  metadata?: Record<string, unknown>;
}

export interface DiagnosticsSnapshot {
  generatedAt: string;
  appVersion: string;
  buildGitSha: string;
  overallStatus: SubsystemHealthStatus;
  system: SystemResourceSnapshot;
  http: HttpTelemetrySnapshot;
  websocket: WsTelemetrySnapshot;
  subsystems: SubsystemHealth[];
  workers: WorkerProcessInfo[];
  historyPointsRetained: number;
  logsRetained: number;
}

export interface DiagnosticsHistoryResponse {
  points: MetricsHistoryPoint[];
  retentionCap: number;
}

export interface DiagnosticsLogsResponse {
  entries: StructuredLogEntry[];
  retentionCap: number;
}

export interface DiagnosticsLogsFilter {
  level?: string;
  category?: string;
  q?: string;
  limit?: number;
}
