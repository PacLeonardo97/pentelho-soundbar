use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::infrastructure::repositories::queue::{MAX_UNIFIED_QUEUE_SIZE, MediaQueueRepository};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderQueueRequest {
    pub ids: Vec<Uuid>,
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
        ("limit" = Option<u64>, Query, description = "Items per page (1-100)")
    ),
    responses((status = 200, body = PaginatedResponse<Value>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<Value>>> {
    let pagination = Pagination::from_query(&query)?;
    let repo = MediaQueueRepository::new(state.db.clone());
    Ok(Json(repo.list(pagination)?))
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
    let repo = MediaQueueRepository::new(state.db.clone());
    repo.reorder(&ids)?;
    broadcast_queue_updated(&state);
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    post,
    path = "/api/queue/shuffle",
    responses((status = 200, body = OkResponse))
)]
pub async fn shuffle_queue(State(state): State<AppState>) -> AppResult<Json<OkResponse>> {
    let repo = MediaQueueRepository::new(state.db.clone());
    repo.shuffle()?;
    broadcast_queue_updated(&state);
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
    let repo = MediaQueueRepository::new(state.db.clone());
    repo.remove(&id.to_string())?;
    broadcast_queue_updated(&state);
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/queue",
    responses((status = 200, body = OkResponse))
)]
pub async fn clear_queue(State(state): State<AppState>) -> AppResult<Json<OkResponse>> {
    let repo = MediaQueueRepository::new(state.db.clone());
    repo.clear()?;
    broadcast_queue_updated(&state);
    Ok(Json(OkResponse { ok: true }))
}

fn broadcast_queue_updated(state: &AppState) {
    state.broadcast("queue.updated", json!({}));
    state.broadcast("video:queue", json!({}));
    state.broadcast("playback.queue.updated", json!({}));
    state.prefetch.sync(state);
}
