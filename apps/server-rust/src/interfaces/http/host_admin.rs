//! Admin-only HTTP REST API for Host Administration & `TeamSpeak` Panel status.
//! All routes require an authenticated `admin` session (enforced by `middleware::require_auth`).
//! Mutating operations (container control, DNS sync) are strictly `POST` with explicit confirmation.

use axum::extract::{Extension, Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::auth::Session;
use crate::domain::host_admin::HostAdminOverview;
use crate::domain::host_admin::audit::HostAdminAuditEntry;
use crate::domain::host_admin::dns::{CloudflareDnsResponse, DnsSyncOutcome};
use crate::host_agent::contracts::{
    ContainerAction, ContainerControlResponse, ContainerLogsResponse, DEFAULT_LOG_TAIL_LINES,
    HostContainersResponse, HostDiskResponse, HostNetworkResponse, HostStatusResponse,
    MAX_LOG_TAIL_LINES,
};
use crate::shared::error::{AppError, AppResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/host-admin/overview", get(get_overview))
        .route("/api/host-admin/status", get(get_status))
        .route("/api/host-admin/network", get(get_network))
        .route("/api/host-admin/disk", get(get_disk))
        .route("/api/host-admin/containers", get(get_containers))
        .route(
            "/api/host-admin/containers/{name}/logs",
            get(get_container_logs),
        )
        .route(
            "/api/host-admin/containers/{name}/control",
            post(post_container_control),
        )
        .route("/api/host-admin/dns", get(get_dns))
        .route("/api/host-admin/dns/sync", post(post_dns_sync))
        .route("/api/host-admin/audit", get(get_audit))
}

#[utoipa::path(
    get,
    path = "/api/host-admin/overview",
    responses((status = 200, body = HostAdminOverview))
)]
pub async fn get_overview(State(state): State<AppState>) -> Json<HostAdminOverview> {
    Json(state.host_admin.overview().await)
}

#[utoipa::path(
    get,
    path = "/api/host-admin/status",
    responses((status = 200, body = HostStatusResponse))
)]
pub async fn get_status(State(state): State<AppState>) -> AppResult<Json<HostStatusResponse>> {
    state
        .host_admin
        .status()
        .await
        .map(Json)
        .map_err(AppError::service_unavailable)
}

#[utoipa::path(
    get,
    path = "/api/host-admin/network",
    responses((status = 200, body = HostNetworkResponse))
)]
pub async fn get_network(State(state): State<AppState>) -> AppResult<Json<HostNetworkResponse>> {
    state
        .host_admin
        .network()
        .await
        .map(Json)
        .map_err(AppError::service_unavailable)
}

#[derive(Debug, Deserialize)]
pub struct DiskQuery {
    pub path: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/host-admin/disk",
    responses((status = 200, body = HostDiskResponse))
)]
pub async fn get_disk(
    State(state): State<AppState>,
    Query(query): Query<DiskQuery>,
) -> AppResult<Json<HostDiskResponse>> {
    state
        .host_admin
        .disk(query.path.as_deref())
        .await
        .map(Json)
        .map_err(AppError::service_unavailable)
}

#[utoipa::path(
    get,
    path = "/api/host-admin/containers",
    responses((status = 200, body = HostContainersResponse))
)]
pub async fn get_containers(
    State(state): State<AppState>,
) -> AppResult<Json<HostContainersResponse>> {
    state
        .host_admin
        .containers()
        .await
        .map(Json)
        .map_err(AppError::service_unavailable)
}

#[derive(Debug, Deserialize)]
pub struct LogsQuery {
    pub tail: Option<u16>,
}

#[utoipa::path(
    get,
    path = "/api/host-admin/containers/{name}/logs",
    responses((status = 200, body = ContainerLogsResponse))
)]
pub async fn get_container_logs(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(query): Query<LogsQuery>,
) -> AppResult<Json<ContainerLogsResponse>> {
    let tail = query
        .tail
        .unwrap_or(DEFAULT_LOG_TAIL_LINES)
        .clamp(1, MAX_LOG_TAIL_LINES);
    state
        .host_admin
        .container_logs(&name, tail)
        .await
        .map(Json)
        .map_err(map_host_admin_error)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebContainerControlBody {
    pub action: ContainerAction,
    pub confirmed: bool,
}

#[utoipa::path(
    post,
    path = "/api/host-admin/containers/{name}/control",
    request_body = WebContainerControlBody,
    responses((status = 200, body = ContainerControlResponse))
)]
pub async fn post_container_control(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Path(name): Path<String>,
    Json(body): Json<WebContainerControlBody>,
) -> AppResult<Json<ContainerControlResponse>> {
    if !body.confirmed {
        return Err(AppError::bad_request(
            "Confirmação explícita obrigatória para controlar containers.",
        ));
    }
    if !state.host_admin.config.is_container_allowed(&name) {
        return Err(AppError::forbidden(format!(
            "Container '{name}' não está na lista de containers permitidos."
        )));
    }
    let request_id = Uuid::new_v4().to_string();
    state
        .host_admin
        .control_container(
            &name,
            body.action,
            &session.username,
            "web",
            None,
            request_id,
        )
        .await
        .map(Json)
        .map_err(map_host_admin_error)
}

#[utoipa::path(
    get,
    path = "/api/host-admin/dns",
    responses((status = 200, body = CloudflareDnsResponse))
)]
pub async fn get_dns(State(state): State<AppState>) -> AppResult<Json<CloudflareDnsResponse>> {
    state
        .host_admin
        .cloudflare_dns()
        .await
        .map(Json)
        .map_err(AppError::service_unavailable)
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebDnsSyncBody {
    pub confirmed: bool,
}

#[utoipa::path(
    post,
    path = "/api/host-admin/dns/sync",
    request_body = WebDnsSyncBody,
    responses((status = 200, body = DnsSyncOutcome))
)]
pub async fn post_dns_sync(
    State(state): State<AppState>,
    Extension(session): Extension<Session>,
    Json(body): Json<WebDnsSyncBody>,
) -> AppResult<Json<DnsSyncOutcome>> {
    if !body.confirmed {
        return Err(AppError::bad_request(
            "Confirmação explícita obrigatória para executar sincronização DNS.",
        ));
    }
    state
        .host_admin
        .trigger_dns_sync(&session.username, "web", None)
        .await
        .map(Json)
        .map_err(|msg| {
            if msg.contains("intervalo de 30 segundos") || msg.contains("em andamento") {
                AppError::conflict(msg)
            } else if msg.contains("Configure ") || msg.contains("precisa ser") {
                AppError::bad_request(msg)
            } else {
                AppError::service_unavailable(msg)
            }
        })
}

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub limit: Option<u32>,
}

#[utoipa::path(
    get,
    path = "/api/host-admin/audit",
    responses((status = 200, body = [HostAdminAuditEntry]))
)]
pub async fn get_audit(
    State(state): State<AppState>,
    Query(query): Query<AuditQuery>,
) -> Json<Vec<HostAdminAuditEntry>> {
    Json(state.host_admin.recent_audit(query.limit.unwrap_or(25)))
}

fn map_host_admin_error(msg: String) -> AppError {
    if msg.contains("não está na lista") || msg.contains("protegido") || msg.contains("bloqueada")
    {
        AppError::forbidden(msg)
    } else if msg.contains("não encontrado") {
        AppError::not_found(msg)
    } else if msg.contains("inválido") {
        AppError::bad_request(msg)
    } else {
        AppError::service_unavailable(msg)
    }
}
