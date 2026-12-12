use axum::extract::{Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::AppState;
use crate::infrastructure::diagnostics::exporters::{
    build_sanitized_export, render_otel_json, render_prometheus,
};
use crate::infrastructure::diagnostics::registry::{MAX_HISTORY_POINTS, MAX_LOG_ENTRIES};
use crate::infrastructure::diagnostics::{
    DiagnosticsSnapshot, MetricsHistoryPoint, StructuredLogEntry,
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQuery {
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogsQuery {
    pub level: Option<String>,
    pub category: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/diagnostics", get(get_diagnostics))
        .route("/api/diagnostics/history", get(get_diagnostics_history))
        .route("/api/diagnostics/logs", get(get_diagnostics_logs))
        .route("/api/diagnostics/export", get(export_diagnostics))
        .route("/api/diagnostics/metrics", get(get_prometheus_metrics))
        .route("/api/diagnostics/otel", get(get_otel_metrics))
}

#[utoipa::path(
    get,
    path = "/api/diagnostics",
    responses((status = 200, description = "Real-time global system and subsystem diagnostics snapshot"))
)]
pub async fn get_diagnostics(State(state): State<AppState>) -> Json<DiagnosticsSnapshot> {
    Json(state.diagnostics.collect_snapshot(&state))
}

#[utoipa::path(
    get,
    path = "/api/diagnostics/history",
    responses((status = 200, description = "Bounded time-series history of system and runtime metrics"))
)]
pub async fn get_diagnostics_history(
    State(state): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> Json<Value> {
    let limit = query.limit.unwrap_or(MAX_HISTORY_POINTS);
    let points: Vec<MetricsHistoryPoint> = state.diagnostics.history(limit);
    Json(json!({
        "points": points,
        "retentionCap": MAX_HISTORY_POINTS,
    }))
}

#[utoipa::path(
    get,
    path = "/api/diagnostics/logs",
    responses((status = 200, description = "Filtered sanitized structured diagnostic logs"))
)]
pub async fn get_diagnostics_logs(
    State(state): State<AppState>,
    Query(query): Query<LogsQuery>,
) -> Json<Value> {
    let limit = query.limit.unwrap_or(100);
    let entries: Vec<StructuredLogEntry> = state.diagnostics.logs(
        query.level.as_deref(),
        query.category.as_deref(),
        query.q.as_deref(),
        limit,
    );
    Json(json!({
        "entries": entries,
        "retentionCap": MAX_LOG_ENTRIES,
    }))
}

#[utoipa::path(
    get,
    path = "/api/diagnostics/export",
    responses((status = 200, description = "Sanitized downloadable JSON diagnostic bundle"))
)]
pub async fn export_diagnostics(State(state): State<AppState>) -> Response {
    let snapshot = state.diagnostics.collect_snapshot(&state);
    let history = state.diagnostics.history(MAX_HISTORY_POINTS);
    let logs = state.diagnostics.logs(None, None, None, MAX_LOG_ENTRIES);
    let bundle = build_sanitized_export(&snapshot, &history, &logs);

    let mut response = Json(bundle).into_response();
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"soundbot-diagnostics.json\""),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[utoipa::path(
    get,
    path = "/api/diagnostics/metrics",
    responses((status = 200, description = "Prometheus text exposition 0.0.4 metrics"))
)]
pub async fn get_prometheus_metrics(State(state): State<AppState>) -> Response {
    let snapshot = state.diagnostics.collect_snapshot(&state);
    let body = render_prometheus(&snapshot);
    let mut response = body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[utoipa::path(
    get,
    path = "/api/diagnostics/otel",
    responses((status = 200, description = "OpenTelemetry OTLP/JSON resourceMetrics payload"))
)]
pub async fn get_otel_metrics(State(state): State<AppState>) -> Json<Value> {
    let snapshot = state.diagnostics.collect_snapshot(&state);
    Json(render_otel_json(&snapshot))
}
