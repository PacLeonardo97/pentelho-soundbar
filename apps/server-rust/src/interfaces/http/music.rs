use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::audio::playback::PlaybackItem;
use crate::domain::history::MediaTarget;
use crate::infrastructure::music_provider::{
    MUSIC_MAX_PLAYLIST_SIZE, MUSIC_SEARCH_LIMIT, MusicSearchResult, classify_music_url,
    resolve_with_ytdlp, search_with_ytdlp,
};
use crate::infrastructure::repositories::music::{
    MusicHistoryRow, MusicPlaylist, MusicPlaylistDetail, MusicRepository, MusicTrack,
};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Deserialize)]
pub struct SearchMusicQuery {
    pub query: String,
    #[serde(default = "default_provider")]
    pub provider: String,
}

fn default_provider() -> String {
    "all".to_owned()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MusicUrlRequest {
    pub url: String,
    #[serde(default)]
    pub target: Option<MediaTarget>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePlaylistRequest {
    pub name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrackIdRequest {
    pub track_id: i64,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/music/search", get(search_music))
        .route("/api/music/resolve", post(resolve_music))
        .route("/api/music/queue", post(queue_music))
        .route(
            "/api/music/playlists",
            get(list_playlists).post(create_playlist),
        )
        .route(
            "/api/music/playlists/{id}",
            get(get_playlist).delete(delete_playlist),
        )
        .route("/api/music/playlists/{id}/tracks", post(add_playlist_track))
        .route(
            "/api/music/favorites",
            get(list_favorites).post(add_favorite),
        )
        .route("/api/music/favorites/{id}", delete(delete_favorite))
        .route("/api/music/history", get(music_history))
}

#[utoipa::path(
    get,
    path = "/api/music/search",
    params(
        ("query" = String, Query, description = "Search query"),
        ("provider" = Option<String>, Query, description = "all | youtube | youtube_music | spotify")
    ),
    responses((status = 200, body = Vec<MusicSearchResult>))
)]
pub async fn search_music(
    State(state): State<AppState>,
    Query(params): Query<SearchMusicQuery>,
) -> AppResult<Json<Vec<MusicSearchResult>>> {
    let q = params.query.trim();
    if q.is_empty() || q.len() > 300 {
        return Err(AppError::bad_request("Query inválida"));
    }
    let timeout = state.settings.operational().music_search_timeout_seconds;
    let items = search_with_ytdlp(q, &params.provider, MUSIC_SEARCH_LIMIT, timeout).await?;
    Ok(Json(items))
}

#[utoipa::path(
    post,
    path = "/api/music/resolve",
    request_body = MusicUrlRequest,
    responses((status = 200, body = MusicTrack))
)]
pub async fn resolve_music(
    State(state): State<AppState>,
    Json(body): Json<MusicUrlRequest>,
) -> AppResult<Json<MusicTrack>> {
    if !state.settings.application().music_enabled {
        return Err(AppError::service_unavailable("Music Player desativado"));
    }
    let (kind, url) = classify_music_url(&body.url)?;
    let timeout = state.settings.operational().music_stream_timeout_seconds;
    let resolved = resolve_with_ytdlp(&url, kind, timeout).await?;
    let repo = MusicRepository::new(state.db.clone());
    Ok(Json(repo.save_track(&resolved)?))
}

#[utoipa::path(
    post,
    path = "/api/music/queue",
    request_body = MusicUrlRequest,
    responses((status = 200, body = PlaybackItem))
)]
pub async fn queue_music(
    State(state): State<AppState>,
    Json(body): Json<MusicUrlRequest>,
) -> AppResult<Json<PlaybackItem>> {
    if !state.settings.application().music_enabled {
        return Err(AppError::service_unavailable("Music Player desativado"));
    }
    let (kind, url) = classify_music_url(&body.url)?;
    let timeout = state.settings.operational().music_stream_timeout_seconds;
    let resolved = resolve_with_ytdlp(&url, kind, timeout).await?;
    let repo = MusicRepository::new(state.db.clone());
    let saved = repo.save_track(&resolved)?;
    let item = state.playback.enqueue_music_for(
        saved.id,
        "web".to_owned(),
        Some("admin".to_owned()),
        "web".to_owned(),
        body.target.unwrap_or_default(),
    )?;
    state.broadcast("queue.updated", json!({}));
    state.prefetch.sync(&state);
    Ok(Json(item))
}

#[utoipa::path(get, path = "/api/music/playlists", responses((status = 200, body = Vec<MusicPlaylist>)))]
pub async fn list_playlists(State(state): State<AppState>) -> AppResult<Json<Vec<MusicPlaylist>>> {
    let repo = MusicRepository::new(state.db.clone());
    Ok(Json(repo.list_playlists()?))
}

#[utoipa::path(
    post,
    path = "/api/music/playlists",
    request_body = CreatePlaylistRequest,
    responses((status = 200, body = MusicPlaylist))
)]
pub async fn create_playlist(
    State(state): State<AppState>,
    Json(body): Json<CreatePlaylistRequest>,
) -> AppResult<Json<MusicPlaylist>> {
    let name = body.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(AppError::bad_request("Nome da playlist inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    let created = repo.create_playlist(name)?;
    if let Ok(val) = serde_json::to_value(&created) {
        state.broadcast("music.playlist.created", val);
    }
    Ok(Json(created))
}

#[utoipa::path(
    get,
    path = "/api/music/playlists/{id}",
    params(("id" = i64, Path, description = "Playlist ID")),
    responses((status = 200, body = MusicPlaylistDetail))
)]
pub async fn get_playlist(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<MusicPlaylistDetail>> {
    if id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    Ok(Json(repo.get_playlist(id)?))
}

#[utoipa::path(
    post,
    path = "/api/music/playlists/{id}/tracks",
    params(("id" = i64, Path, description = "Playlist ID")),
    request_body = TrackIdRequest,
    responses((status = 200, body = OkResponse))
)]
pub async fn add_playlist_track(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<TrackIdRequest>,
) -> AppResult<Json<OkResponse>> {
    if id <= 0 || body.track_id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    repo.add_playlist_track(id, body.track_id, MUSIC_MAX_PLAYLIST_SIZE)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/music/playlists/{id}",
    params(("id" = i64, Path, description = "Playlist ID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn delete_playlist(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    if id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    repo.delete_playlist(id)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(get, path = "/api/music/favorites", responses((status = 200, body = Vec<MusicTrack>)))]
pub async fn list_favorites(State(state): State<AppState>) -> AppResult<Json<Vec<MusicTrack>>> {
    let repo = MusicRepository::new(state.db.clone());
    Ok(Json(repo.list_favorites()?))
}

#[utoipa::path(
    post,
    path = "/api/music/favorites",
    request_body = TrackIdRequest,
    responses((status = 200, body = OkResponse))
)]
pub async fn add_favorite(
    State(state): State<AppState>,
    Json(body): Json<TrackIdRequest>,
) -> AppResult<Json<OkResponse>> {
    if body.track_id <= 0 {
        return Err(AppError::bad_request("trackId inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    repo.add_favorite(body.track_id)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/music/favorites/{id}",
    params(("id" = i64, Path, description = "Track ID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn delete_favorite(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    if id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    let repo = MusicRepository::new(state.db.clone());
    repo.delete_favorite(id)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(get, path = "/api/music/history", responses((status = 200, body = Vec<MusicHistoryRow>)))]
pub async fn music_history(State(state): State<AppState>) -> AppResult<Json<Vec<MusicHistoryRow>>> {
    let repo = MusicRepository::new(state.db.clone());
    Ok(Json(repo.history()?))
}
