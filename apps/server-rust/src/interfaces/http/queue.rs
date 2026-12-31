use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::history::MediaTarget;
use crate::infrastructure::repositories::queue::MAX_UNIFIED_QUEUE_SIZE;
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderQueueRequest {
    pub ids: Vec<Uuid>,
    #[serde(default)]
    pub target: Option<MediaTarget>,
}

fn parse_optional_target(query: &HashMap<String, String>) -> AppResult<Option<MediaTarget>> {
    match query.get("target").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.trim().eq_ignore_ascii_case("all") => {
            Ok(Some(raw.parse::<MediaTarget>()?))
        }
        _ => Ok(None),
    }
}

fn parse_optional_kind(query: &HashMap<String, String>) -> AppResult<Option<&'static str>> {
    match query.get("kind").map(|s| s.trim()) {
        None | Some("" | "all") => Ok(None),
        Some("sound") => Ok(Some("sound")),
        Some("music") => Ok(Some("music")),
        Some("video") => Ok(Some("video")),
        Some(other) => Err(AppError::bad_request(format!(
            "Tipo de mídia inválido na fila: '{other}'. Use sound, music ou video"
        ))),
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/queue", get(list_queue).delete(clear_queue))
        .route("/api/queue/reorder", patch(reorder_queue))
        .route("/api/queue/shuffle", post(shuffle_queue))
        .route("/api/queue/{id}", delete(remove_queue_item))
}

#[utoipa::path(
    get,
    path = "/api/queue",
    params(
        ("page" = Option<u64>, Query, description = "Page number"),
        ("limit" = Option<u64>, Query, description = "Items per page (1-100)"),
        ("target" = Option<String>, Query, description = "Optional playback target filter (all, teamspeak, discord, web)"),
        ("kind" = Option<String>, Query, description = "Optional media kind filter (all, sound, music, video)")
    ),
    responses((status = 200, body = PaginatedResponse<Value>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<Value>>> {
    let pagination = Pagination::from_query(&query)?;
    let target = parse_optional_target(&query)?;
    let kind = parse_optional_kind(&query)?;
    let queue = state.queue.clone();
    let page = tokio::task::spawn_blocking(move || queue.list_filtered(pagination, target, kind))
        .await
        .map_err(|err| AppError::internal(format!("Falha ao consultar fila: {err}")))??;
    Ok(Json(page))
}

#[utoipa::path(
    patch,
    path = "/api/queue/reorder",
    request_body = ReorderQueueRequest,
    responses(
        (status = 200, body = OkResponse),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn reorder_queue(
    State(state): State<AppState>,
    Json(body): Json<ReorderQueueRequest>,
) -> AppResult<Json<OkResponse>> {
    if body.ids.len() > MAX_UNIFIED_QUEUE_SIZE {
        return Err(AppError::bad_request("Lista de IDs excede o limite"));
    }
    let ids: Vec<String> = body.ids.into_iter().map(|id| id.to_string()).collect();
    state.queue.reorder_for(&state, &ids, body.target)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    post,
    path = "/api/queue/shuffle",
    params(
        ("target" = Option<String>, Query, description = "Optional playback target filter (all, teamspeak, discord, web)")
    ),
    responses((status = 200, body = OkResponse))
)]
#[allow(clippy::implicit_hasher)]
pub async fn shuffle_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<OkResponse>> {
    let target = parse_optional_target(&query)?;
    state.queue.shuffle_for(&state, target)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/queue/{id}",
    params(("id" = Uuid, Path, description = "Queue item UUID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn remove_queue_item(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OkResponse>> {
    state.queue.remove(&state, &id.to_string())?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/queue",
    params(
        ("target" = Option<String>, Query, description = "Optional playback target filter (all, teamspeak, discord, web)"),
        ("kind" = Option<String>, Query, description = "Optional media kind filter (all, sound, music, video)")
    ),
    responses((status = 200, body = OkResponse))
)]
#[allow(clippy::implicit_hasher)]
pub async fn clear_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<OkResponse>> {
    let target = parse_optional_target(&query)?;
    let kind = parse_optional_kind(&query)?;
    state.queue.clear_filtered(&state, target, kind)?;
    Ok(Json(OkResponse { ok: true }))
}
