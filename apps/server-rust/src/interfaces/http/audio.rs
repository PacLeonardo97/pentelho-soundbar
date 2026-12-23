use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::audio::playback::{PlaybackItem, PlaybackStatus, RepeatMode};
use crate::domain::history::MediaTarget;
use crate::infrastructure::repositories::soundboard::SoundboardRepository;
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::Pagination;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaySoundRequest {
    pub sound_id: i64,
    #[serde(default)]
    pub target: Option<MediaTarget>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SeekRequest {
    pub position_ms: u64,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VolumeRequest {
    pub volume: u8,
    #[serde(default)]
    pub target: Option<MediaTarget>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PausedResponse {
    pub paused: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RepeatResponse {
    pub repeat: RepeatMode,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VolumeResponse {
    pub volume: u8,
    pub target: MediaTarget,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/commands/{id}/execute", post(execute_command))
        .route("/api/playback/status", get(playback_status))
        .route(
            "/api/playback/queue",
            get(playback_queue).delete(clear_playback_queue),
        )
        .route(
            "/api/playback/queue/{id}",
            delete(remove_playback_queue_item),
        )
        .route("/api/playback/play", post(play_sound))
        .route("/api/playback/stop", post(stop_playback))
        .route("/api/playback/skip", post(skip_playback))
        .route("/api/playback/pause", post(pause_playback))
        .route("/api/playback/resume", post(resume_playback))
        .route("/api/playback/shuffle", post(shuffle_playback))
        .route("/api/playback/previous", post(previous_playback))
        .route("/api/playback/repeat", post(cycle_repeat))
        .route("/api/playback/seek", post(seek_playback))
        .route("/api/playback/volume", post(set_volume))
        .route("/api/music/volume", post(set_music_volume))
}

#[utoipa::path(
    post,
    path = "/api/commands/{id}/execute",
    params(("id" = i64, Path, description = "Command ID")),
    responses(
        (status = 200, body = PlaybackItem),
        (status = 404, body = crate::shared::error::ErrorBody),
        (status = 429, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn execute_command(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<PlaybackItem>> {
    if id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    let repo = SoundboardRepository::new(state.db.clone());
    let cmd = repo
        .get_command(id)?
        .filter(|c| c.enabled != 0)
        .ok_or_else(|| AppError::not_found("Comando indisponível"))?;

    state
        .playback
        .check_and_record_cooldown(cmd.id, "web", cmd.cooldown_seconds)?;
    let item = state.playback.enqueue_sound(
        cmd.sound_id,
        Some(cmd.id),
        "web".to_owned(),
        Some("admin".to_owned()),
        "web".to_owned(),
    )?;
    broadcast_queue(&state);
    Ok(Json(item))
}

#[utoipa::path(
    get,
    path = "/api/playback/status",
    responses((status = 200, body = PlaybackStatus))
)]
pub async fn playback_status(State(state): State<AppState>) -> Json<PlaybackStatus> {
    Json(state.playback.status())
}

#[utoipa::path(
    get,
    path = "/api/playback/queue",
    responses((status = 200, body = Vec<Value>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn playback_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<Value>>> {
    let target = match query.get("target").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.trim().eq_ignore_ascii_case("all") => {
            Some(raw.parse::<MediaTarget>()?)
        }
        _ => None,
    };
    let page = state.playback.queue_repo().list_for(
        Pagination {
            page: 1,
            limit: 1000,
            offset: 0,
        },
        target,
    )?;
    Ok(Json(page.data))
}

#[utoipa::path(
    post,
    path = "/api/playback/play",
    request_body = PlaySoundRequest,
    responses(
        (status = 200, body = PlaybackItem),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn play_sound(
    State(state): State<AppState>,
    Json(body): Json<PlaySoundRequest>,
) -> AppResult<Json<PlaybackItem>> {
    if body.sound_id <= 0 {
        return Err(AppError::bad_request("soundId inválido"));
    }
    let repo = SoundboardRepository::new(state.db.clone());
    if repo.get_sound(body.sound_id)?.is_none() {
        return Err(AppError::not_found("Som não encontrado"));
    }
    let item = state.playback.enqueue_sound_for(
        body.sound_id,
        None,
        "web".to_owned(),
        None,
        "web".to_owned(),
        body.target.unwrap_or_default(),
    )?;
    broadcast_queue(&state);
    Ok(Json(item))
}

#[utoipa::path(post, path = "/api/playback/stop", responses((status = 200, body = OkResponse)))]
pub async fn stop_playback(State(state): State<AppState>) -> Json<OkResponse> {
    state.playback.stop();
    state.broadcast("playback.stopped", json!({}));
    Json(OkResponse { ok: true })
}

#[utoipa::path(post, path = "/api/playback/skip", responses((status = 200, body = OkResponse)))]
pub async fn skip_playback(State(state): State<AppState>) -> Json<OkResponse> {
    state.playback.skip();
    state.broadcast("playback.skipped", json!({}));
    Json(OkResponse { ok: true })
}

#[utoipa::path(post, path = "/api/playback/pause", responses((status = 200, body = PausedResponse)))]
pub async fn pause_playback(State(state): State<AppState>) -> Json<PausedResponse> {
    let paused = state.playback.pause();
    state.broadcast("playback.paused", json!({ "paused": paused }));
    if let Some(snap) = state.now_playing.set_audio_paused(paused) {
        state.broadcast("now_playing.updated", json!(snap));
    }
    Json(PausedResponse { paused })
}

#[utoipa::path(post, path = "/api/playback/resume", responses((status = 200, body = PausedResponse)))]
pub async fn resume_playback(State(state): State<AppState>) -> Json<PausedResponse> {
    let paused = state.playback.resume();
    state.broadcast("playback.resumed", json!({ "paused": paused }));
    if let Some(snap) = state.now_playing.set_audio_paused(paused) {
        state.broadcast("now_playing.updated", json!(snap));
    }
    Json(PausedResponse { paused })
}

#[utoipa::path(post, path = "/api/playback/shuffle", responses((status = 200, body = OkResponse)))]
pub async fn shuffle_playback(State(state): State<AppState>) -> AppResult<Json<OkResponse>> {
    state.playback.queue_repo().shuffle()?;
    broadcast_queue(&state);
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(post, path = "/api/playback/previous", responses((status = 200, body = OkResponse)))]
pub async fn previous_playback(State(state): State<AppState>) -> Json<OkResponse> {
    state.playback.previous();
    Json(OkResponse { ok: true })
}

#[utoipa::path(post, path = "/api/playback/repeat", responses((status = 200, body = RepeatResponse)))]
pub async fn cycle_repeat(State(state): State<AppState>) -> Json<RepeatResponse> {
    let repeat = state.playback.cycle_repeat();
    state.broadcast("playback.repeat.changed", json!(repeat));
    Json(RepeatResponse { repeat })
}

#[utoipa::path(
    post,
    path = "/api/playback/seek",
    request_body = SeekRequest,
    responses((status = 200, body = OkResponse))
)]
pub async fn seek_playback(
    State(state): State<AppState>,
    Json(body): Json<SeekRequest>,
) -> AppResult<Json<OkResponse>> {
    if body.position_ms > 86_400_000 {
        return Err(AppError::bad_request("Posição de seek fora do limite"));
    }
    state.playback.seek(body.position_ms);
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    post,
    path = "/api/playback/volume",
    request_body = VolumeRequest,
    responses((status = 200, body = VolumeResponse))
)]
pub async fn set_volume(
    State(state): State<AppState>,
    Json(body): Json<VolumeRequest>,
) -> AppResult<Json<VolumeResponse>> {
    if body.volume > 100 {
        return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
    }
    let target = body.target.unwrap_or_default();
    let volume = state.playback.set_volume_for(target, body.volume);
    if target == MediaTarget::TeamSpeak {
        let mut next = state.settings.application();
        next.volume = volume;
        let _ = state.settings.update_application(next);
    }
    state.broadcast(
        "playback.volume.changed",
        json!({ "volume": volume, "target": target }),
    );
    Ok(Json(VolumeResponse { volume, target }))
}

#[utoipa::path(
    post,
    path = "/api/music/volume",
    request_body = VolumeRequest,
    responses((status = 200, body = VolumeResponse))
)]
pub async fn set_music_volume(
    State(state): State<AppState>,
    Json(body): Json<VolumeRequest>,
) -> AppResult<Json<VolumeResponse>> {
    if body.volume > 100 {
        return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
    }
    let target = body.target.unwrap_or_default();
    let volume = state.playback.set_music_volume_for(target, body.volume);
    if target == MediaTarget::TeamSpeak {
        let mut next = state.settings.application();
        next.music_volume = volume;
        let _ = state.settings.update_application(next);
    }
    state.broadcast(
        "playback.music_volume.changed",
        json!({ "volume": volume, "target": target }),
    );
    Ok(Json(VolumeResponse { volume, target }))
}

#[utoipa::path(delete, path = "/api/playback/queue", responses((status = 200, body = OkResponse)))]
pub async fn clear_playback_queue(State(state): State<AppState>) -> AppResult<Json<OkResponse>> {
    state.playback.queue_repo().clear()?;
    broadcast_queue(&state);
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/playback/queue/{id}",
    params(("id" = Uuid, Path, description = "Queue item UUID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn remove_playback_queue_item(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OkResponse>> {
    state.playback.queue_repo().remove(&id.to_string())?;
    broadcast_queue(&state);
    Ok(Json(OkResponse { ok: true }))
}

fn broadcast_queue(state: &AppState) {
    state.broadcast("queue.updated", json!({}));
    state.broadcast("video:queue", json!({}));
    state.broadcast("playback.queue.updated", json!({}));
}
