use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::config::env::NodeEnv;
use crate::domain::audio::playback::RepeatMode;
use crate::domain::history::MediaTarget;
use crate::domain::torrent::engine::{TorrentFileEntry, TorrentResolutionResponse};
use crate::domain::video::player::{VideoPlaybackStatus, VideoPlayerState};
use crate::infrastructure::music_provider::{
    resolve_youtube_video_with_ytdlp, search_youtube_videos_with_ytdlp,
};
use crate::infrastructure::repositories::queue::{MediaQueueRecord, MediaQueueRequestContext};
use crate::infrastructure::repositories::video::{
    NewVideo, VideoHistoryItem, VideoItem, VideoRepository,
};
use crate::infrastructure::video_probe::{generate_thumbnail, probe_video};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};
use crate::shared::security::assert_scoped_path;

/// Maximum uploaded video file size (2 GiB), matching NGINX `client_max_body_size 2049m`.
const MAX_VIDEO_UPLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_VIDEO_MULTIPART_BYTES: usize = 2_148_532_224;
const ALLOWED_VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi"];

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateVideoRequest {
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlayVideoRequest {
    #[serde(default = "default_local")]
    pub provider: String,
    pub video_id: Option<Uuid>,
    pub source_url: Option<String>,
    pub resolution_id: Option<Uuid>,
    pub file_index: Option<i64>,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
}

fn parse_video_target(query: &HashMap<String, String>) -> AppResult<Option<MediaTarget>> {
    match query.get("target").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.trim().eq_ignore_ascii_case("all") => {
            Ok(Some(raw.parse::<MediaTarget>()?))
        }
        _ => Ok(None),
    }
}

fn require_video_target(target: Option<&str>) -> AppResult<MediaTarget> {
    let raw = target
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::bad_request("Destino da reprodução obrigatório (web, teamspeak ou discord)")
        })?;
    raw.parse::<MediaTarget>()
}

fn parse_optional_video_target(target: Option<&str>) -> AppResult<Option<MediaTarget>> {
    match target.map(str::trim) {
        None | Some("") => Ok(None),
        Some(raw) => Ok(Some(raw.parse::<MediaTarget>()?)),
    }
}

fn default_local() -> String {
    "local".to_owned()
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoSeekRequest {
    pub position: f64,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoVolumeRequest {
    pub volume: u8,
    #[serde(default)]
    pub target: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoRepeatRequest {
    pub repeat: Option<RepeatMode>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TorrentResolveRequest {
    pub magnet: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoReorderRequest {
    pub ids: Vec<Uuid>,
    #[serde(default)]
    pub target: Option<String>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/videos", get(list_videos))
        .route(
            "/api/videos/upload",
            post(upload_video).layer(DefaultBodyLimit::max(MAX_VIDEO_MULTIPART_BYTES)),
        )
        .route("/api/videos/search", get(search_videos))
        .route(
            "/api/videos/queue",
            get(list_video_queue)
                .post(enqueue_video)
                .delete(clear_video_queue),
        )
        .route("/api/videos/queue/reorder", patch(reorder_video_queue))
        .route("/api/videos/queue/{id}", delete(remove_video_queue_item))
        .route("/api/videos/history", get(list_video_history))
        .route("/api/videos/player", get(video_player_status))
        .route("/api/videos/player/play", post(play_video))
        .route("/api/videos/player/seek", post(seek_video))
        .route("/api/videos/player/volume", post(video_volume))
        .route("/api/videos/player/stop", post(stop_video))
        .route("/api/videos/player/pause", post(pause_video))
        .route("/api/videos/player/resume", post(resume_video))
        .route("/api/videos/player/next", post(next_video))
        .route("/api/videos/player/previous", post(previous_video))
        .route("/api/videos/player/shuffle", post(shuffle_video))
        .route("/api/videos/player/repeat", post(repeat_video))
        .route("/api/videos/torrent/resolve", post(resolve_torrent))
        .route(
            "/api/videos/torrent/resolutions/{id}/files",
            get(list_torrent_files),
        )
        .route(
            "/api/videos/{id}",
            get(get_video).patch(update_video).delete(delete_video),
        )
        .route("/api/videos/{id}/thumbnail", get(video_thumbnail))
}

/// RAII guard deleting an incomplete temporary upload file if the request fails or is cancelled.
struct TempUploadGuard {
    path: Option<PathBuf>,
}

impl TempUploadGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempUploadGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn extension_for_video(filename: &str) -> AppResult<&'static str> {
    let ext = FsPath::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map_or_default(str::to_ascii_lowercase);
    ALLOWED_VIDEO_EXTENSIONS
        .iter()
        .copied()
        .find(|allowed| *allowed == ext)
        .ok_or_else(|| {
            AppError::bad_request(
                "Formato de vídeo não suportado. Envie um arquivo MP4, MKV, WebM, MOV ou AVI.",
            )
        })
}

fn mime_for_video_ext(ext: &str) -> &'static str {
    match ext {
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        _ => "video/mp4",
    }
}

#[utoipa::path(
    post,
    path = "/api/videos/upload",
    responses(
        (status = 200, body = VideoItem),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 413, body = crate::shared::error::ErrorBody)
    )
)]
#[allow(clippy::too_many_lines)]
pub async fn upload_video(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> AppResult<(StatusCode, Json<VideoItem>)> {
    if !state.settings.application().video_local_enabled {
        return Err(AppError::service_unavailable(
            "Biblioteca local de vídeos desativada nas configurações",
        ));
    }

    let video_id = Uuid::now_v7().to_string();
    let temp_path = state
        .env
        .storage
        .videos_dir
        .join(format!(".upload-{video_id}.tmp"));
    assert_scoped_path(&state.env.storage.videos_dir, &temp_path)?;
    let mut temp_guard = TempUploadGuard::new(temp_path.clone());

    let mut title_field: Option<String> = None;
    let mut description_field = String::new();
    let mut original_filename: Option<String> = None;
    let mut detected_ext: Option<&'static str> = None;
    let mut written_bytes: u64 = 0;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|err| AppError::bad_request(format!("Falha ao ler upload multipart: {err}")))?
    {
        match field.name() {
            Some("title") => {
                let text = field.text().await.map_err(|_| {
                    AppError::bad_request("Título inválido no formulário de upload")
                })?;
                title_field = Some(text);
            }
            Some("description") => {
                description_field = field.text().await.map_err(|_| {
                    AppError::bad_request("Descrição inválida no formulário de upload")
                })?;
            }
            Some("file") => {
                let filename = field
                    .file_name()
                    .map(ToOwned::to_owned)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::bad_request("Nome do arquivo de vídeo ausente"))?;
                let ext = extension_for_video(&filename)?;
                original_filename = Some(filename);
                detected_ext = Some(ext);

                let mut out = tokio::fs::File::create(&temp_path).await?;
                while let Some(chunk) = field.chunk().await.map_err(|err| {
                    AppError::bad_request(format!("Upload interrompido ou inválido: {err}"))
                })? {
                    written_bytes = written_bytes.saturating_add(chunk.len() as u64);
                    if written_bytes > MAX_VIDEO_UPLOAD_BYTES {
                        return Err(AppError::payload_too_large(
                            "O vídeo excede o limite máximo de 2 GB.",
                        ));
                    }
                    out.write_all(&chunk).await?;
                }
                out.flush().await?;
                out.sync_data().await?;
            }
            _ => {}
        }
    }

    let Some(ext) = detected_ext else {
        return Err(AppError::bad_request(
            "Selecione um arquivo de vídeo para enviar.",
        ));
    };
    if written_bytes == 0 {
        return Err(AppError::bad_request(
            "O arquivo de vídeo enviado está vazio.",
        ));
    }

    let title = title_field
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            original_filename.as_deref().and_then(|name| {
                FsPath::new(name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
        })
        .ok_or_else(|| AppError::bad_request("Título do vídeo obrigatório"))?;
    if title.len() > 200 {
        return Err(AppError::bad_request("Título excede 200 caracteres"));
    }
    let description = description_field.trim().to_owned();
    if description.len() > 5000 {
        return Err(AppError::bad_request("Descrição excede 5000 caracteres"));
    }

    // Validate actual media content and extract metadata via StreamForge ffprobe.
    let probe = probe_video(&temp_path).await.map_err(|_| {
        AppError::bad_request(
            "Arquivo inválido ou corrompido: nenhuma trilha de vídeo reconhecida.",
        )
    })?;

    let stored_filename = format!("{video_id}.{ext}");
    let final_path = state.env.storage.videos_dir.join(&stored_filename);
    assert_scoped_path(&state.env.storage.videos_dir, &final_path)?;
    tokio::fs::rename(&temp_path, &final_path).await?;
    temp_guard.disarm();

    let thumb_path = state
        .env
        .storage
        .thumbnails_dir
        .join(format!("{video_id}.jpg"));
    if assert_scoped_path(&state.env.storage.thumbnails_dir, &thumb_path).is_ok() {
        let thumb_video_path = final_path.clone();
        tokio::spawn(async move {
            if let Err(err) = generate_thumbnail(&thumb_video_path, &thumb_path).await {
                tracing::debug!(error = %err, "video thumbnail generation skipped");
            }
        });
    }

    let size_bytes = i64::try_from(written_bytes).unwrap_or(i64::MAX);
    let repo = VideoRepository::new(state.db.clone());
    let inserted = match repo.insert(&NewVideo {
        id: video_id,
        title,
        description,
        stored_filename,
        mime_type: mime_for_video_ext(ext).to_owned(),
        duration: probe.duration_secs,
        width: i64::from(probe.width.unwrap_or(0)),
        height: i64::from(probe.height.unwrap_or(0)),
        fps: probe.fps.unwrap_or(0.0),
        size_bytes,
    }) {
        Ok(item) => item,
        Err(err) => {
            let _ = tokio::fs::remove_file(&final_path).await;
            return Err(err);
        }
    };

    Ok((StatusCode::CREATED, Json(inserted)))
}

#[utoipa::path(get, path = "/api/videos", responses((status = 200, body = PaginatedResponse<VideoItem>)))]
#[allow(clippy::implicit_hasher)]
pub async fn list_videos(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<VideoItem>>> {
    let pagination = Pagination::from_query(&query)?;
    let repo = VideoRepository::new(state.db.clone());
    Ok(Json(repo.list(pagination, None)?))
}

#[utoipa::path(get, path = "/api/videos/search", responses((status = 200, body = PaginatedResponse<VideoItem>)))]
#[allow(clippy::implicit_hasher)]
pub async fn search_videos(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<VideoItem>>> {
    let q = query
        .get("q")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.len() <= 2048)
        .ok_or_else(|| AppError::bad_request("Parâmetro q obrigatório"))?;
    let provider = query.get("provider").map_or("local", String::as_str);
    let pagination = Pagination::from_query(&query)?;

    match provider {
        "youtube" => {
            if !state.settings.application().video_youtube_enabled {
                return Err(AppError::service_unavailable(
                    "Vídeos do YouTube desativados",
                ));
            }
            let timeout = state.settings.operational().music_search_timeout_seconds;
            let videos = search_youtube_videos_with_ytdlp(q, 12, timeout).await?;
            let total = videos.len() as u64;
            let start = usize::try_from(pagination.offset).unwrap_or(usize::MAX);
            let limit = usize::try_from(pagination.limit).unwrap_or(20);
            let page_items = videos.into_iter().skip(start).take(limit).collect();
            Ok(Json(pagination.response(page_items, total)))
        }
        "local" => {
            let repo = VideoRepository::new(state.db.clone());
            Ok(Json(repo.list(pagination, Some(q))?))
        }
        _ => Err(AppError::bad_request("Provedor de busca inválido")),
    }
}

#[utoipa::path(get, path = "/api/videos/{id}", responses((status = 200, body = VideoItem)))]
pub async fn get_video(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<VideoItem>> {
    let repo = VideoRepository::new(state.db.clone());
    let video = repo
        .get(&id.to_string())?
        .ok_or_else(|| AppError::not_found("Vídeo não encontrado"))?;
    Ok(Json(video.item))
}

#[utoipa::path(patch, path = "/api/videos/{id}", request_body = UpdateVideoRequest, responses((status = 200, body = VideoItem)))]
pub async fn update_video(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateVideoRequest>,
) -> AppResult<Json<VideoItem>> {
    let title = body.title.map(|t| t.trim().to_owned());
    if let Some(ref t) = title
        && (t.is_empty() || t.len() > 200)
    {
        return Err(AppError::bad_request("Título inválido"));
    }
    if let Some(ref d) = body.description
        && d.len() > 5000
    {
        return Err(AppError::bad_request("Descrição excede 5000 caracteres"));
    }
    let repo = VideoRepository::new(state.db.clone());
    Ok(Json(repo.update(
        &id.to_string(),
        title.as_deref(),
        body.description.as_deref(),
    )?))
}

#[utoipa::path(delete, path = "/api/videos/{id}", responses((status = 200, body = OkResponse)))]
pub async fn delete_video(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OkResponse>> {
    let repo = VideoRepository::new(state.db.clone());
    let removed = repo
        .delete(&id.to_string())?
        .ok_or_else(|| AppError::not_found("Vídeo não encontrado"))?;
    let video_path = state.env.storage.videos_dir.join(&removed.stored_filename);
    if assert_scoped_path(&state.env.storage.videos_dir, &video_path).is_ok() {
        let _ = tokio::fs::remove_file(&video_path).await;
    }
    let thumb_path = state
        .env
        .storage
        .thumbnails_dir
        .join(format!("{}.jpg", removed.item.id));
    if assert_scoped_path(&state.env.storage.thumbnails_dir, &thumb_path).is_ok() {
        let _ = tokio::fs::remove_file(&thumb_path).await;
    }
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(get, path = "/api/videos/{id}/thumbnail", responses((status = 200, description = "JPEG thumbnail")))]
pub async fn video_thumbnail(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let repo = VideoRepository::new(state.db.clone());
    let video = repo
        .get(&id.to_string())?
        .ok_or_else(|| AppError::not_found("Vídeo não encontrado"))?;
    let path = state
        .env
        .storage
        .thumbnails_dir
        .join(format!("{}.jpg", video.item.id));
    assert_scoped_path(&state.env.storage.thumbnails_dir, &path)?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| AppError::not_found("Thumbnail não disponível"))?;
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    Ok(response)
}

#[utoipa::path(get, path = "/api/videos/queue", responses((status = 200, body = PaginatedResponse<Value>)))]
#[allow(clippy::implicit_hasher)]
pub async fn list_video_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<Value>>> {
    let pagination = Pagination::from_query(&query)?;
    let target = parse_video_target(&query)?;
    Ok(Json(state.queue.list_for(pagination, target)?))
}

#[utoipa::path(post, path = "/api/videos/queue", request_body = PlayVideoRequest, responses((status = 200, body = OkResponse)))]
pub async fn enqueue_video(
    State(state): State<AppState>,
    Json(body): Json<PlayVideoRequest>,
) -> AppResult<Json<OkResponse>> {
    let target = require_video_target(body.target.as_deref())?;
    let item = resolve_video_item(&state, &body).await?;
    let current_state = state.video_player.status().state;
    let is_idle = matches!(
        current_state,
        VideoPlayerState::Idle | VideoPlayerState::Stopped | VideoPlayerState::Error
    );

    if is_idle {
        let state_bg = state.clone();
        let item_bg = item;
        tokio::spawn(async move {
            if let Err(err) = state_bg
                .video_player
                .start_broadcast_for(&state_bg, item_bg, target)
                .await
            {
                tracing::warn!(error = %err, "auto-start queued video/torrent failed");
                state_bg.broadcast("video:error", json!({ "error": err.to_string() }));
            }
        });
        crate::domain::queue::broadcast_queue_changed(&state);
        return Ok(Json(OkResponse { ok: true }));
    }

    let record = MediaQueueRecord {
        id: Uuid::now_v7().to_string(),
        kind: "video".to_owned(),
        target_adapter: target,
        resource_id: Some(item.id.clone()),
        provider: Some(item.provider.clone()),
        payload: serde_json::to_value(&item)?,
        request: MediaQueueRequestContext {
            requested_by: "web".to_owned(),
            requested_name: Some("admin".to_owned()),
            source: "web".to_owned(),
            command_name: None,
            command_id: None,
            channel_id: state.teamspeak.status().channel_id,
            correlation_id: None,
        },
    };
    state.queue.enqueue(&state, &record, false)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(patch, path = "/api/videos/queue/reorder", request_body = VideoReorderRequest, responses((status = 200, body = OkResponse)))]
pub async fn reorder_video_queue(
    State(state): State<AppState>,
    Json(body): Json<VideoReorderRequest>,
) -> AppResult<Json<OkResponse>> {
    let target = parse_optional_video_target(body.target.as_deref())?;
    let ids: Vec<String> = body.ids.into_iter().map(|i| i.to_string()).collect();
    state.queue.reorder_for(&state, &ids, target)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(delete, path = "/api/videos/queue/{id}", responses((status = 200, body = OkResponse)))]
pub async fn remove_video_queue_item(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<OkResponse>> {
    state.queue.remove(&state, &id.to_string())?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(delete, path = "/api/videos/queue", responses((status = 200, body = OkResponse)))]
#[allow(clippy::implicit_hasher)]
pub async fn clear_video_queue(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<OkResponse>> {
    let target = parse_video_target(&query)?;
    state.queue.clear_for(&state, target)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(get, path = "/api/videos/history", responses((status = 200, body = PaginatedResponse<VideoHistoryItem>)))]
#[allow(clippy::implicit_hasher)]
pub async fn list_video_history(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<VideoHistoryItem>>> {
    let pagination = Pagination::from_query(&query)?;
    let target = parse_video_target(&query)?;
    let repo = VideoRepository::new(state.db.clone());
    Ok(Json(repo.history_for(pagination, target)?))
}

#[utoipa::path(get, path = "/api/videos/player", responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn video_player_status(State(state): State<AppState>) -> Json<VideoPlaybackStatus> {
    Json(state.video_player.status())
}

#[utoipa::path(post, path = "/api/videos/player/play", request_body = PlayVideoRequest, responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn play_video(
    State(state): State<AppState>,
    Json(body): Json<PlayVideoRequest>,
) -> AppResult<Json<VideoPlaybackStatus>> {
    let target = require_video_target(body.target.as_deref())?;
    let item = resolve_video_item(&state, &body).await?;
    let status = state
        .video_player
        .start_broadcast_for(&state, item, target)
        .await?;
    Ok(Json(status))
}

#[utoipa::path(post, path = "/api/videos/player/seek", request_body = VideoSeekRequest, responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn seek_video(
    State(state): State<AppState>,
    Json(body): Json<VideoSeekRequest>,
) -> AppResult<Json<VideoPlaybackStatus>> {
    if !body.position.is_finite() || body.position < 0.0 {
        return Err(AppError::bad_request("Posição inválida"));
    }
    Ok(Json(state.video_player.seek(&state, body.position).await?))
}

#[utoipa::path(post, path = "/api/videos/player/volume", request_body = VideoVolumeRequest, responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn video_volume(
    State(state): State<AppState>,
    Json(body): Json<VideoVolumeRequest>,
) -> AppResult<Json<VideoPlaybackStatus>> {
    let target =
        parse_optional_video_target(body.target.as_deref())?.unwrap_or(MediaTarget::TeamSpeak);
    if body.volume > 100 {
        return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
    }
    Ok(Json(
        state
            .video_player
            .set_volume_for(&state, body.volume, target)
            .await?,
    ))
}

#[utoipa::path(post, path = "/api/videos/player/stop", responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn stop_video(State(state): State<AppState>) -> Json<VideoPlaybackStatus> {
    Json(state.video_player.stop_broadcast(&state).await)
}

#[utoipa::path(post, path = "/api/videos/player/pause", responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn pause_video(State(state): State<AppState>) -> AppResult<Json<VideoPlaybackStatus>> {
    Ok(Json(state.video_player.pause(&state).await?))
}

#[utoipa::path(post, path = "/api/videos/player/resume", responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn resume_video(State(state): State<AppState>) -> AppResult<Json<VideoPlaybackStatus>> {
    Ok(Json(state.video_player.resume(&state).await?))
}

#[utoipa::path(post, path = "/api/videos/player/next", responses((status = 200, body = VideoPlaybackStatus)))]
#[allow(clippy::implicit_hasher)]
pub async fn next_video(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<VideoPlaybackStatus>> {
    let requested_target = parse_video_target(&query)?;
    let active_target = requested_target.or_else(|| state.video_player.status().target);
    let _ = state.video_player.stop_broadcast(&state).await;
    if let Some(next_record) = state.queue.dequeue_video_for(active_target)?
        && let Ok(next_item) = serde_json::from_value::<VideoItem>(next_record.payload)
    {
        crate::domain::queue::broadcast_queue_changed(&state);
        let status = state
            .video_player
            .start_broadcast_for(&state, next_item, next_record.target_adapter)
            .await?;
        return Ok(Json(status));
    }
    Ok(Json(state.video_player.status()))
}

#[utoipa::path(post, path = "/api/videos/player/previous", responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn previous_video(State(state): State<AppState>) -> Json<VideoPlaybackStatus> {
    Json(state.video_player.status())
}

#[utoipa::path(post, path = "/api/videos/player/shuffle", responses((status = 200, body = OkResponse)))]
#[allow(clippy::implicit_hasher)]
pub async fn shuffle_video(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<OkResponse>> {
    let target = parse_video_target(&query)?;
    state.queue.shuffle_for(&state, target)?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(post, path = "/api/videos/player/repeat", request_body = VideoRepeatRequest, responses((status = 200, body = VideoPlaybackStatus)))]
pub async fn repeat_video(
    State(state): State<AppState>,
    Json(body): Json<VideoRepeatRequest>,
) -> Json<VideoPlaybackStatus> {
    Json(state.video_player.set_repeat(body.repeat))
}

#[utoipa::path(
    post,
    path = "/api/videos/torrent/resolve",
    request_body = TorrentResolveRequest,
    responses(
        (status = 200, body = TorrentResolutionResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
#[allow(clippy::implicit_hasher)]
pub async fn resolve_torrent(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    Json(body): Json<TorrentResolveRequest>,
) -> AppResult<Json<TorrentResolutionResponse>> {
    let pagination = Pagination::from_query(&query)?;
    let result = if state.env.node_env == NodeEnv::Test {
        state
            .torrent
            .resolve_opportunistic(&body.magnet, pagination)?
    } else {
        state
            .torrent
            .resolve_magnet_live(&body.magnet, pagination, Duration::from_secs(25))
            .await?
    };
    Ok(Json(result))
}

#[utoipa::path(
    get,
    path = "/api/videos/torrent/resolutions/{id}/files",
    params(("id" = Uuid, Path, description = "Resolution UUID")),
    responses((status = 200, body = PaginatedResponse<TorrentFileEntry>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_torrent_files(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<TorrentFileEntry>>> {
    let pagination = Pagination::from_query(&query)?;
    Ok(Json(
        state
            .torrent
            .list_resolution_files(&id.to_string(), pagination)?,
    ))
}

async fn resolve_video_item(state: &AppState, body: &PlayVideoRequest) -> AppResult<VideoItem> {
    if body.provider == "local" {
        let vid = body
            .video_id
            .ok_or_else(|| AppError::bad_request("videoId obrigatório para vídeo local"))?;
        let repo = VideoRepository::new(state.db.clone());
        return repo
            .get(&vid.to_string())?
            .map(|s| s.item)
            .ok_or_else(|| AppError::not_found("Vídeo não encontrado"));
    }

    if body.provider == "youtube" {
        if !state.settings.application().video_youtube_enabled {
            return Err(AppError::service_unavailable(
                "Vídeos do YouTube desativados",
            ));
        }
        let url = body
            .source_url
            .as_deref()
            .ok_or_else(|| AppError::bad_request("sourceUrl obrigatório para vídeo do YouTube"))?;
        let timeout = state.settings.operational().music_stream_timeout_seconds;
        return resolve_youtube_video_with_ytdlp(url, timeout).await;
    }

    if body.provider == "torrent" {
        if let Some(res_id) = body.resolution_id {
            let source = state.torrent.register_source(
                &res_id.to_string(),
                body.file_index,
                body.title.as_deref(),
                body.description.as_deref(),
            )?;
            return Ok(VideoItem {
                id: source.id,
                title: source.title,
                description: source.description,
                provider: "torrent".to_owned(),
                mime_type: "video/mp4".to_owned(),
                duration: 0.0,
                size_bytes: source.file_size,
                width: 1280,
                height: 720,
                fps: 24.0,
                thumbnail_url: String::new(),
                created_at: source.created_at,
                source_url: Some(source.magnet),
            });
        }
        if let Some(vid) = body.video_id {
            let source = state
                .torrent
                .get_source(&vid.to_string())?
                .ok_or_else(|| AppError::not_found("Fonte de torrent não encontrada"))?;
            return Ok(VideoItem {
                id: source.id,
                title: source.title,
                description: source.description,
                provider: "torrent".to_owned(),
                mime_type: "video/mp4".to_owned(),
                duration: 0.0,
                size_bytes: source.file_size,
                width: 1280,
                height: 720,
                fps: 24.0,
                thumbnail_url: String::new(),
                created_at: source.created_at,
                source_url: Some(source.magnet),
            });
        }
    }

    let id = body
        .video_id
        .or(body.resolution_id)
        .unwrap_or_else(Uuid::new_v4)
        .to_string();
    Ok(VideoItem {
        id: id.clone(),
        title: body
            .title
            .clone()
            .or_else(|| body.source_url.clone())
            .unwrap_or_else(|| "Vídeo".to_owned()),
        description: String::new(),
        provider: body.provider.clone(),
        mime_type: "video/mp4".to_owned(),
        duration: 0.0,
        size_bytes: 0,
        width: 1280,
        height: 720,
        fps: 24.0,
        thumbnail_url: format!("/api/videos/{id}/thumbnail"),
        created_at: String::new(),
        source_url: body.source_url.clone(),
    })
}
