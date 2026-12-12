use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::infrastructure::diagnostics::registry::sanitize_json;
use crate::infrastructure::diagnostics::types::{
    DiagnosticsSnapshot, MeasurementSource, MetricsHistoryPoint, StructuredLogEntry,
    SubsystemHealthStatus,
};

/// Renders measured/estimated metrics in Prometheus text exposition format (`0.0.4`).
///
/// Unavailable metrics are intentionally omitted rather than exported as misleading zeros.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn render_prometheus(snapshot: &DiagnosticsSnapshot) -> String {
    let mut out = String::with_capacity(2048);

    let _ = writeln!(
        out,
        "# HELP soundbot_build_info Build and runtime metadata for SoundBot."
    );
    let _ = writeln!(out, "# TYPE soundbot_build_info gauge");
    let _ = writeln!(
        out,
        "soundbot_build_info{{version=\"{}\",git_sha=\"{}\",os=\"{}\",arch=\"{}\"}} 1",
        escape_label(&snapshot.app_version),
        escape_label(&snapshot.build_git_sha),
        escape_label(&snapshot.system.os),
        escape_label(&snapshot.system.arch),
    );

    if let Some(uptime) = snapshot.system.uptime_seconds.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_uptime_seconds Process uptime in seconds."
        );
        let _ = writeln!(out, "# TYPE soundbot_uptime_seconds counter");
        let _ = writeln!(out, "soundbot_uptime_seconds {uptime}");
    }

    if snapshot.system.cpu_usage_percent.source != MeasurementSource::Unavailable
        && let Some(cpu) = snapshot.system.cpu_usage_percent.value
    {
        let _ = writeln!(
            out,
            "# HELP soundbot_system_cpu_usage_percent System CPU utilization percentage."
        );
        let _ = writeln!(out, "# TYPE soundbot_system_cpu_usage_percent gauge");
        let _ = writeln!(out, "soundbot_system_cpu_usage_percent {cpu}");
    }

    if let Some(mem_used) = snapshot.system.memory_used_bytes.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_system_memory_used_bytes System RAM currently in use in bytes."
        );
        let _ = writeln!(out, "# TYPE soundbot_system_memory_used_bytes gauge");
        let _ = writeln!(out, "soundbot_system_memory_used_bytes {mem_used}");
    }

    if let Some(mem_total) = snapshot.system.memory_total_bytes.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_system_memory_total_bytes Total system RAM in bytes."
        );
        let _ = writeln!(out, "# TYPE soundbot_system_memory_total_bytes gauge");
        let _ = writeln!(out, "soundbot_system_memory_total_bytes {mem_total}");
    }

    if let Some(rss) = snapshot.system.process_rss_bytes.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_process_resident_memory_bytes Resident set size of soundbot-server in bytes."
        );
        let _ = writeln!(out, "# TYPE soundbot_process_resident_memory_bytes gauge");
        let _ = writeln!(out, "soundbot_process_resident_memory_bytes {rss}");
    }

    if let Some(temp) = snapshot.system.cpu_temperature_celsius.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_cpu_temperature_celsius CPU thermal sensor reading in Celsius."
        );
        let _ = writeln!(out, "# TYPE soundbot_cpu_temperature_celsius gauge");
        let _ = writeln!(out, "soundbot_cpu_temperature_celsius {temp}");
    }

    if let Some(db_bytes) = snapshot.system.database_bytes.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_sqlite_size_bytes SQLite database file size in bytes."
        );
        let _ = writeln!(out, "# TYPE soundbot_sqlite_size_bytes gauge");
        let _ = writeln!(out, "soundbot_sqlite_size_bytes {db_bytes}");
    }

    if let Some(rx) = snapshot.system.network.rx_bytes_total.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_network_rx_bytes_total Total received bytes across non-loopback interfaces."
        );
        let _ = writeln!(out, "# TYPE soundbot_network_rx_bytes_total counter");
        let _ = writeln!(out, "soundbot_network_rx_bytes_total {rx}");
    }

    if let Some(tx) = snapshot.system.network.tx_bytes_total.value {
        let _ = writeln!(
            out,
            "# HELP soundbot_network_tx_bytes_total Total transmitted bytes across non-loopback interfaces."
        );
        let _ = writeln!(out, "# TYPE soundbot_network_tx_bytes_total counter");
        let _ = writeln!(out, "soundbot_network_tx_bytes_total {tx}");
    }

    let _ = writeln!(
        out,
        "# HELP soundbot_http_requests_total Total HTTP requests handled."
    );
    let _ = writeln!(out, "# TYPE soundbot_http_requests_total counter");
    let _ = writeln!(
        out,
        "soundbot_http_requests_total {}",
        snapshot.http.total_requests
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_http_requests_in_flight Current in-flight HTTP requests."
    );
    let _ = writeln!(out, "# TYPE soundbot_http_requests_in_flight gauge");
    let _ = writeln!(
        out,
        "soundbot_http_requests_in_flight {}",
        snapshot.http.in_flight
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_http_errors_total HTTP error responses by class."
    );
    let _ = writeln!(out, "# TYPE soundbot_http_errors_total counter");
    let _ = writeln!(
        out,
        "soundbot_http_errors_total{{class=\"4xx\"}} {}",
        snapshot.http.error_4xx
    );
    let _ = writeln!(
        out,
        "soundbot_http_errors_total{{class=\"5xx\"}} {}",
        snapshot.http.error_5xx
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_http_latency_p95_ms Rolling p95 HTTP request latency in milliseconds."
    );
    let _ = writeln!(out, "# TYPE soundbot_http_latency_p95_ms gauge");
    let _ = writeln!(
        out,
        "soundbot_http_latency_p95_ms {}",
        snapshot.http.p95_latency_ms
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_ws_active_clients Active authenticated WebSocket connections."
    );
    let _ = writeln!(out, "# TYPE soundbot_ws_active_clients gauge");
    let _ = writeln!(
        out,
        "soundbot_ws_active_clients {}",
        snapshot.websocket.active_clients
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_ws_messages_sent_total Total WebSocket messages delivered."
    );
    let _ = writeln!(out, "# TYPE soundbot_ws_messages_sent_total counter");
    let _ = writeln!(
        out,
        "soundbot_ws_messages_sent_total {}",
        snapshot.websocket.messages_sent
    );

    let _ = writeln!(
        out,
        "# HELP soundbot_subsystem_health Subsystem health (1=healthy, 0.5=degraded, 0=unavailable/disabled)."
    );
    let _ = writeln!(out, "# TYPE soundbot_subsystem_health gauge");
    for sub in &snapshot.subsystems {
        let score = match sub.status {
            SubsystemHealthStatus::Healthy => "1",
            SubsystemHealthStatus::Degraded => "0.5",
            SubsystemHealthStatus::Unavailable | SubsystemHealthStatus::Disabled => "0",
        };
        let _ = writeln!(
            out,
            "soundbot_subsystem_health{{subsystem=\"{}\",category=\"{}\"}} {}",
            escape_label(&sub.id),
            escape_label(&sub.category),
            score
        );
    }

    out
}

/// Renders an OpenTelemetry OTLP/JSON (`resourceMetrics`) payload without requiring any
/// external OTLP collector or sidecar.
#[must_use]
pub fn render_otel_json(snapshot: &DiagnosticsSnapshot) -> Value {
    let time_unix_nano = chrono::Utc::now()
        .timestamp_nanos_opt()
        .unwrap_or(0)
        .to_string();

    let mut metrics = vec![
        otel_gauge_u64(
            "soundbot.http.requests.total",
            "1",
            snapshot.http.total_requests,
            &time_unix_nano,
        ),
        otel_gauge_f64(
            "soundbot.http.latency.p95",
            "ms",
            snapshot.http.p95_latency_ms,
            &time_unix_nano,
        ),
        otel_gauge_u64(
            "soundbot.ws.clients.active",
            "1",
            snapshot.websocket.active_clients,
            &time_unix_nano,
        ),
    ];

    if let Some(uptime) = snapshot.system.uptime_seconds.value {
        metrics.push(otel_gauge_u64(
            "soundbot.process.uptime",
            "s",
            uptime,
            &time_unix_nano,
        ));
    }
    if let Some(cpu) = snapshot.system.cpu_usage_percent.value {
        metrics.push(otel_gauge_f64(
            "system.cpu.utilization",
            "%",
            cpu,
            &time_unix_nano,
        ));
    }
    if let Some(rss) = snapshot.system.process_rss_bytes.value {
        metrics.push(otel_gauge_u64(
            "process.memory.rss",
            "By",
            rss,
            &time_unix_nano,
        ));
    }
    if let Some(temp) = snapshot.system.cpu_temperature_celsius.value {
        metrics.push(otel_gauge_f64(
            "system.cpu.temperature",
            "Cel",
            temp,
            &time_unix_nano,
        ));
    }

    json!({
        "resourceMetrics": [
            {
                "resource": {
                    "attributes": [
                        { "key": "service.name", "value": { "stringValue": "pentelho-soundbar" } },
                        { "key": "service.version", "value": { "stringValue": snapshot.app_version } },
                        { "key": "service.commit", "value": { "stringValue": snapshot.build_git_sha } },
                        { "key": "os.type", "value": { "stringValue": snapshot.system.os } },
                        { "key": "host.arch", "value": { "stringValue": snapshot.system.arch } },
                    ]
                },
                "scopeMetrics": [
                    {
                        "scope": {
                            "name": "soundbot.diagnostics",
                            "version": snapshot.app_version,
                        },
                        "metrics": metrics,
                    }
                ]
            }
        ]
    })
}

/// Builds a sanitized downloadable JSON diagnostic bundle (zero secrets, tokens, or credentials).
#[must_use]
pub fn build_sanitized_export(
    snapshot: &DiagnosticsSnapshot,
    history: &[MetricsHistoryPoint],
    logs: &[StructuredLogEntry],
) -> Value {
    sanitize_json(json!({
        "schemaVersion": "1.0",
        "exportedAt": chrono::Utc::now().to_rfc3339(),
        "sanitized": true,
        "snapshot": snapshot,
        "history": history,
        "logs": logs,
    }))
}

fn otel_gauge_u64(name: &str, unit: &str, value: u64, time_unix_nano: &str) -> Value {
    json!({
        "name": name,
        "unit": unit,
        "gauge": {
            "dataPoints": [
                {
                    "timeUnixNano": time_unix_nano,
                    "asInt": value.to_string(),
                }
            ]
        }
    })
}

fn otel_gauge_f64(name: &str, unit: &str, value: f64, time_unix_nano: &str) -> Value {
    json!({
        "name": name,
        "unit": unit,
        "gauge": {
            "dataPoints": [
                {
                    "timeUnixNano": time_unix_nano,
                    "asDouble": value,
                }
            ]
        }
    })
}

fn escape_label(raw: &str) -> String {
    raw.replace('\\', "\\\\").replace('"', "\\\"")
}
