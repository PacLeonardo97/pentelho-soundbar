use axum::extract::{Path, State};
use axum::routing::{get, patch};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::infrastructure::repositories::events::{
    EventTrigger, EventsRepository, NewEventTrigger,
};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};

const VALID_EVENT_TYPES: &[&str] = &["user.joined", "user.left", "user.moved"];

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateEventRequest {
    pub event_type: String,
    pub target_uid: Option<String>,
    pub channel_id: Option<String>,
    pub sound_id: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateEventRequest {
    pub event_type: Option<String>,
    pub target_uid: Option<String>,
    pub channel_id: Option<String>,
    pub sound_id: Option<i64>,
    pub enabled: Option<bool>,
}

const fn default_true() -> bool {
    true
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/events", get(list_events).post(create_event))
        .route("/api/events/{id}", patch(update_event).delete(delete_event))
}

fn validate_event_type(event_type: &str) -> AppResult<()> {
    if !VALID_EVENT_TYPES.contains(&event_type) {
        return Err(AppError::bad_request("Tipo de evento inválido"));
    }
    Ok(())
}

fn validate_positive_id(id: i64, label: &str) -> AppResult<()> {
    if id <= 0 {
        return Err(AppError::bad_request(format!("{label} inválido")));
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/events",
    responses((status = 200, body = Vec<EventTrigger>))
)]
pub async fn list_events(State(state): State<AppState>) -> AppResult<Json<Vec<EventTrigger>>> {
    let repo = EventsRepository::new(state.db.clone());
    Ok(Json(repo.list()?))
}

#[utoipa::path(
    post,
    path = "/api/events",
    request_body = CreateEventRequest,
    responses(
        (status = 200, body = EventTrigger),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn create_event(
    State(state): State<AppState>,
    Json(body): Json<CreateEventRequest>,
) -> AppResult<Json<EventTrigger>> {
    validate_event_type(&body.event_type)?;
    validate_positive_id(body.sound_id, "sound_id")?;
    let repo = EventsRepository::new(state.db.clone());
    let created = repo.create(&NewEventTrigger {
        event_type: body.event_type,
        target_uid: body.target_uid,
        channel_id: body.channel_id,
        sound_id: body.sound_id,
        enabled: body.enabled,
    })?;
    Ok(Json(created))
}

#[utoipa::path(
    patch,
    path = "/api/events/{id}",
    params(("id" = i64, Path, description = "Event trigger ID")),
    request_body = UpdateEventRequest,
    responses(
        (status = 200, body = EventTrigger),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn update_event(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateEventRequest>,
) -> AppResult<Json<EventTrigger>> {
    validate_positive_id(id, "id")?;
    let repo = EventsRepository::new(state.db.clone());
    let old = repo
        .get(id)?
        .ok_or_else(|| AppError::not_found("Evento não encontrado"))?;

    let event_type = body.event_type.unwrap_or(old.event_type);
    validate_event_type(&event_type)?;
    let sound_id = body.sound_id.unwrap_or(old.sound_id);
    validate_positive_id(sound_id, "sound_id")?;

    let updated = repo.update(
        id,
        &NewEventTrigger {
            event_type,
            target_uid: body.target_uid.or(old.target_uid),
            channel_id: body.channel_id.or(old.channel_id),
            sound_id,
            enabled: body.enabled.unwrap_or(old.enabled != 0),
        },
    )?;
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/api/events/{id}",
    params(("id" = i64, Path, description = "Event trigger ID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn delete_event(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    validate_positive_id(id, "id")?;
    let repo = EventsRepository::new(state.db.clone());
    repo.delete(id)?;
    Ok(Json(OkResponse { ok: true }))
}
