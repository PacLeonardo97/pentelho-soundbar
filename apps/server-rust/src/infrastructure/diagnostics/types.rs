use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Provenance of a diagnostic metric so the UI and exporters never confuse real OS readings
/// with estimates or unavailable probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementSource {
    /// Directly measured from the OS, process, database, or live runtime counters.
    Measured,
    /// Derived or inferred from static hardware metadata / heuristics.
    Estimated,
    /// Probe not available on this OS/hardware or sensor not exposed.
    Unavailable,
}

/// Typed metric wrapper carrying its value, unit, measurement provenance, and optional reason.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetricValue<T> {
    pub value: Option<T>,
    pub unit: String,
    pub source: MeasurementSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl<T> MetricValue<T> {
    #[must_use]
    pub fn measured(value: T, unit: impl Into<String>) -> Self {
        Self {
            value: Some(value),
            unit: unit.into(),
            source: MeasurementSource::Measured,
            note: None,
        }
    }

    #[must_use]
    pub fn estimated(value: T, unit: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            value: Some(value),
            unit: unit.into(),
            source: MeasurementSource::Estimated,
            note: Some(note.into()),
        }
    }

    #[must_use]
    pub fn unavailable(unit: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            value: None,
            unit: unit.into(),
            source: MeasurementSource::Unavailable,
            note: Some(reason.into()),
        }
    }
}

/// Overall health classification for an individual subsystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubsystemHealthStatus {
    Healthy,
    Degraded,
    Unavailable,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SubsystemHealth {
    pub id: String,
    pub name: String,
    pub category: String,
    pub status: SubsystemHealthStatus,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    pub error_count: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkerProcessInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    pub restarts: u64,
    pub source: MeasurementSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMetricsSnapshot {
    pub rx_bytes_total: MetricValue<u64>,
    pub tx_bytes_total: MetricValue<u64>,
    pub rx_bytes_per_sec: MetricValue<f64>,
    pub tx_bytes_per_sec: MetricValue<f64>,
    pub interfaces: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SystemResourceSnapshot {
    pub os: String,
    pub arch: String,
    pub cpu_model: String,
    pub cpu_cores: u64,
    pub cpu_usage_percent: MetricValue<f64>,
    pub load_average_1m: MetricValue<f64>,
    pub memory_total_bytes: MetricValue<u64>,
    pub memory_used_bytes: MetricValue<u64>,
    pub memory_available_bytes: MetricValue<u64>,
    pub process_rss_bytes: MetricValue<u64>,
    pub process_threads: MetricValue<u64>,
    pub cpu_temperature_celsius: MetricValue<f64>,
    pub data_dir_bytes: MetricValue<u64>,
    pub database_bytes: MetricValue<u64>,
    pub uptime_seconds: MetricValue<u64>,
    pub network: NetworkMetricsSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HttpTelemetrySnapshot {
    pub total_requests: u64,
    pub in_flight: u64,
    pub error_4xx: u64,
    pub error_5xx: u64,
    pub avg_latency_ms: f64,
    pub p95_latency_ms: f64,
    pub requests_per_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WsTelemetrySnapshot {
    pub active_clients: u64,
    pub total_connections: u64,
    pub messages_sent: u64,
    pub lagged_drops: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MetricsHistoryPoint {
    pub timestamp: String,
    pub uptime_seconds: u64,
    pub cpu_usage_percent: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub process_rss_bytes: Option<u64>,
    pub cpu_temperature_celsius: Option<f64>,
    pub http_requests_per_sec: f64,
    pub http_avg_latency_ms: f64,
    pub ws_active_clients: u64,
    pub queue_depth: usize,
    pub rx_bytes_per_sec: Option<f64>,
    pub tx_bytes_per_sec: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StructuredLogEntry {
    pub id: u64,
    pub timestamp: String,
    pub level: String,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSnapshot {
    pub generated_at: String,
    pub app_version: String,
    pub build_git_sha: String,
    pub overall_status: SubsystemHealthStatus,
    pub system: SystemResourceSnapshot,
    pub http: HttpTelemetrySnapshot,
    pub websocket: WsTelemetrySnapshot,
    pub subsystems: Vec<SubsystemHealth>,
    pub workers: Vec<WorkerProcessInfo>,
    pub history_points_retained: usize,
    pub logs_retained: usize,
}
