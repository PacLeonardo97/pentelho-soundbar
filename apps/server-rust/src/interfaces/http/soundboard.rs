use std::collections::HashMap;

use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::commands::{command_from_name, validate_trigger};
use crate::domain::history::MediaTarget;
use crate::infrastructure::audio_probe::inspect_audio;
use crate::infrastructure::repositories::soundboard::{
    Command, NewCommand, NewSound, Sound, SoundboardRepository,
};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateSoundRequest {
    pub name: Option<String>,
    pub volume: Option<i64>,
    #[serde(default)]
    pub target: Option<MediaTarget>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateCommandRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub trigger: Option<String>,
    pub sound_id: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub cooldown_seconds: i64,
    #[serde(default = "default_permission")]
    pub permission: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateCommandRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub trigger: Option<String>,
    pub sound_id: Option<i64>,
    pub enabled: Option<bool>,
    pub cooldown_seconds: Option<i64>,
    pub permission: Option<String>,
}

const fn default_true() -> bool {
    true
}

fn default_permission() -> String {
    "everyone".to_owned()
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/sounds", get(list_sounds).post(upload_sound))
        .route(
            "/api/sounds/{id}",
            get(get_sound).patch(update_sound).delete(delete_sound),
        )
        .route("/api/sounds/{id}/stream", get(stream_sound))
        .route("/api/commands", get(list_commands).post(create_command))
        .route(
            "/api/commands/{id}",
            get(get_command)
                .patch(update_command)
                .delete(delete_command),
        )
}

#[utoipa::path(
    get,
    path = "/api/sounds",
    responses((status = 200, body = Vec<Sound>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_sounds(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<Vec<Sound>>> {
    let target = match query.get("target").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.trim().eq_ignore_ascii_case("all") => {
            Some(raw.parse::<MediaTarget>()?)
        }
        _ => None,
    };
    let repo = SoundboardRepository::new(state.db.clone());
    Ok(Json(repo.list_sounds_for(target)?))
}

#[utoipa::path(
    get,
    path = "/api/sounds/{id}",
    params(("id" = i64, Path, description = "Sound ID")),
    responses(
        (status = 200, body = Sound),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn get_sound(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Sound>> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    let sound = repo
        .get_sound(id)?
        .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
    Ok(Json(sound))
}

#[derive(ToSchema)]
#[allow(dead_code)] // Multipart is streamed by the handler; this type describes the OpenAPI body.
struct UploadSoundBody {
    #[schema(value_type = String, format = Binary)]
    file: Vec<u8>,
    name: Option<String>,
    #[schema(minimum = 0, maximum = 100, default = 50)]
    volume: Option<i64>,
    /// Inclusive start in milliseconds and requires `trim_end_ms`.
    trim_start_ms: Option<u64>,
    /// Exclusive end in milliseconds and requires `trim_start_ms`.
    trim_end_ms: Option<u64>,
}

#[utoipa::path(
    post,
    path = "/api/sounds",
    request_body(content = UploadSoundBody, content_type = "multipart/form-data"),
    responses(
        (status = 200, body = Sound),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 413, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn upload_sound(
    State(state): State<AppState>,
    multipart: Multipart,
) -> AppResult<Json<Sound>> {
    let op = state.settings.operational();
    let max_bytes = u64::from(op.max_upload_size_mb) * 1_048_576;
    let sounds_dir = &state.env.storage.sounds_dir;
    tokio::fs::create_dir_all(sounds_dir).await?;

    let file_id = Uuid::new_v4();
    let temp_path = sounds_dir.join(format!("{file_id}.upload"));
    assert_scoped_path(sounds_dir, &temp_path)?;
    let mut cleanup = UploadCleanup(None);
    let UploadFields {
        original_name,
        name,
        volume,
        trim,
    } = read_upload_fields(multipart, &temp_path, max_bytes, &mut cleanup).await?;
    let display_name = name.unwrap_or_else(|| strip_extension(&original_name));
    let original = inspect_audio(&temp_path, op.max_audio_duration_seconds).await?;
    let mut trimmed = UploadCleanup(None);
    let (source, audio, final_cleanup) = match trim {
        [None, None] => (temp_path, original, &mut cleanup),
        [Some(start), Some(end)] if start < end && end <= original.duration_ms.unsigned_abs() => {
            let path = sounds_dir.join(format!("{file_id}.trim"));
            assert_scoped_path(sounds_dir, &path)?;
            crate::infrastructure::audio_probe::trim_audio(&temp_path, &path, start, end - start)
                .await?;
            trimmed.0 = Some(path.clone());
            let audio = inspect_audio(&path, op.max_audio_duration_seconds).await?;
            std::fs::remove_file(&temp_path)?;
            cleanup.0 = None;
            (path, audio, &mut trimmed)
        }
        _ => {
            return Err(AppError::bad_request(
                "Intervalo de recorte inválido para este áudio",
            ));
        }
    };
    let meta = tokio::fs::metadata(&source).await?;
    if meta.len() > max_bytes {
        return Err(AppError::payload_too_large(
            "Áudio resultante excede o limite de upload",
        ));
    }
    let size_bytes = i64::try_from(meta.len()).unwrap_or(i64::MAX);
    let stored = format!("{file_id}.{}", audio.extension);
    let final_path = sounds_dir.join(&stored);
    assert_scoped_path(sounds_dir, &final_path)?;
    std::fs::rename(&source, &final_path)?;
    final_cleanup.0 = Some(final_path);

    let repo = SoundboardRepository::new(state.db.clone());
    let created = repo.insert_sound(&NewSound {
        name: display_name,
        original_filename: original_name,
        stored_filename: stored.clone(),
        file_path: stored,
        mime_type: audio.mime_type.to_owned(),
        size_bytes,
        duration_ms: audio.duration_ms,
        volume: volume.unwrap_or(50),
    })?;
    final_cleanup.0 = None;

    if let Ok(val) = serde_json::to_value(&created) {
        state.broadcast("sound.created", val);
    }
    Ok(Json(created))
}

struct UploadFields {
    original_name: String,
    name: Option<String>,
    volume: Option<i64>,
    trim: [Option<u64>; 2],
}

async fn read_upload_fields(
    mut multipart: Multipart,
    temp_path: &std::path::Path,
    max_bytes: u64,
    cleanup: &mut UploadCleanup,
) -> AppResult<UploadFields> {
    let mut original_name = None;
    let mut name = None;
    let mut volume = None;
    let mut trim = [None; 2];
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| AppError::bad_request(format!("Falha no upload: {err}")))?
    {
        match field.name() {
            Some("file") if original_name.is_none() => {
                let filename: String = field
                    .file_name()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
                    .take(100)
                    .collect();
                if filename.trim().is_empty() {
                    return Err(AppError::bad_request("Nome de arquivo inválido"));
                }
                write_multipart_to_file(field, temp_path, max_bytes, cleanup).await?;
                original_name = Some(filename);
            }
            Some("name") if name.is_none() => {
                let value = read_upload_text(field, 100).await?;
                if value.trim().is_empty() {
                    return Err(AppError::bad_request("Nome do som inválido"));
                }
                name = Some(value.trim().to_owned());
            }
            Some("volume") if volume.is_none() => {
                volume = Some(
                    read_upload_text(field, 3)
                        .await?
                        .parse::<i64>()
                        .ok()
                        .filter(|value| (0..=100).contains(value))
                        .ok_or_else(|| AppError::bad_request("Volume deve estar entre 0 e 100"))?,
                );
            }
            Some(key @ ("trim_start_ms" | "trim_end_ms")) => {
                let index = usize::from(key == "trim_end_ms");
                if trim[index].is_some() {
                    return Err(AppError::bad_request("Limite de recorte repetido"));
                }
                trim[index] = Some(
                    read_upload_text(field, 20)
                        .await?
                        .parse::<u64>()
                        .map_err(|_| AppError::bad_request("Limite de recorte inválido"))?,
                );
            }
            _ => {
                return Err(AppError::bad_request(
                    "Campo de upload inválido ou repetido",
                ));
            }
        }
    }

    let original_name =
        original_name.ok_or_else(|| AppError::bad_request("Arquivo obrigatório"))?;
    Ok(UploadFields {
        original_name,
        name,
        volume,
        trim,
    })
}

struct UploadCleanup(Option<std::path::PathBuf>);

impl Drop for UploadCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(error) = std::fs::remove_file(path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::error!(kind = ?error.kind(), "Falha ao limpar arquivo de upload");
        }
    }
}

async fn read_upload_text(
    mut field: axum::extract::multipart::Field<'_>,
    limit: usize,
) -> AppResult<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|_| AppError::bad_request("Campo de upload inválido"))?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(AppError::bad_request("Campo de upload excede o limite"));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| AppError::bad_request("Campo de upload inválido"))
}

async fn write_multipart_to_file(
    mut field: axum::extract::multipart::Field<'_>,
    dest: &std::path::Path,
    max_bytes: u64,
    cleanup: &mut UploadCleanup,
) -> AppResult<()> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)?;
    cleanup.0 = Some(dest.to_owned());
    let mut file = tokio::fs::File::from_std(file);
    let mut written: u64 = 0;

    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|err| AppError::bad_request(format!("Falha ao ler upload: {err}")))?
    {
        written = written.saturating_add(chunk.len() as u64);
        if written > max_bytes {
            return Err(AppError::payload_too_large(
                "Arquivo excede o limite de upload",
            ));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(())
}

fn strip_extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => name.to_owned(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/sounds/{id}",
    params(("id" = i64, Path, description = "Sound ID")),
    request_body = UpdateSoundRequest,
    responses((status = 200, body = Option<Sound>))
)]
pub async fn update_sound(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateSoundRequest>,
) -> AppResult<Json<Option<Sound>>> {
    validate_positive_id(id)?;
    let trimmed_name = body.name.map(|n| n.trim().to_owned());
    if let Some(ref n) = trimmed_name
        && (n.is_empty() || n.len() > 100)
    {
        return Err(AppError::bad_request("Nome do som inválido"));
    }
    if let Some(vol) = body.volume
        && !(0..=100).contains(&vol)
    {
        return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
    }
    let repo = SoundboardRepository::new(state.db.clone());
    let updated = repo.update_sound_for(id, trimmed_name.as_deref(), body.volume, body.target)?;
    if let Some(ref row) = updated
        && let Ok(val) = serde_json::to_value(row)
    {
        state.broadcast("sound.updated", val);
    }
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/api/sounds/{id}",
    params(("id" = i64, Path, description = "Sound ID")),
    responses(
        (status = 200, body = OkResponse),
        (status = 404, body = crate::shared::error::ErrorBody),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn delete_sound(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    repo.delete_sound_file(id, &state.env.storage.sounds_dir)?;
    state.broadcast("sound.deleted", json!({ "id": id }));
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    get,
    path = "/api/sounds/{id}/stream",
    params(("id" = i64, Path, description = "Sound ID")),
    responses(
        (status = 200, description = "Audio file stream"),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn stream_sound(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    let row = repo
        .get_sound(id)?
        .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
    let sounds_dir = &state.env.storage.sounds_dir;
    let full_path = sounds_dir.join(&row.file_path);
    assert_scoped_path(sounds_dir, &full_path)?;
    let bytes = tokio::fs::read(&full_path).await?;
    let content_type = HeaderValue::from_str(&row.mime_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, content_type);
    Ok(response)
}

#[utoipa::path(
    get,
    path = "/api/commands",
    responses((status = 200, body = Vec<Command>))
)]
pub async fn list_commands(State(state): State<AppState>) -> AppResult<Json<Vec<Command>>> {
    let repo = SoundboardRepository::new(state.db.clone());
    Ok(Json(repo.list_commands()?))
}

#[utoipa::path(
    get,
    path = "/api/commands/{id}",
    params(("id" = i64, Path, description = "Command ID")),
    responses((status = 200, body = Option<Command>))
)]
pub async fn get_command(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<Option<Command>>> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    Ok(Json(repo.get_command(id)?))
}

#[utoipa::path(
    post,
    path = "/api/commands",
    request_body = CreateCommandRequest,
    responses(
        (status = 200, body = Command),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn create_command(
    State(state): State<AppState>,
    Json(body): Json<CreateCommandRequest>,
) -> AppResult<Json<Command>> {
    let name = body.name.trim().to_owned();
    validate_command_fields(
        &name,
        &body.description,
        body.sound_id,
        body.cooldown_seconds,
        &body.permission,
    )?;
    let raw_trigger = body.trigger.unwrap_or_else(|| command_from_name(&name));
    let trig = validate_trigger(&raw_trigger)?;

    let repo = SoundboardRepository::new(state.db.clone());
    let created = repo.insert_command(&NewCommand {
        name,
        description: body.description,
        trigger: trig,
        sound_id: body.sound_id,
        enabled: i64::from(body.enabled),
        cooldown_seconds: body.cooldown_seconds,
        permission: body.permission,
    })?;
    if let Ok(val) = serde_json::to_value(&created) {
        state.broadcast("command.created", val);
    }
    Ok(Json(created))
}

#[utoipa::path(
    patch,
    path = "/api/commands/{id}",
    params(("id" = i64, Path, description = "Command ID")),
    request_body = UpdateCommandRequest,
    responses(
        (status = 200, body = Command),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn update_command(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateCommandRequest>,
) -> AppResult<Json<Command>> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    let old = repo
        .get_command(id)?
        .ok_or_else(|| AppError::not_found("Comando não encontrado"))?;

    let name = body.name.map_or(old.name, |n| n.trim().to_owned());
    let description = body.description.unwrap_or(old.description);
    let trigger = match body.trigger {
        Some(raw) => validate_trigger(&raw)?,
        None => old.trigger,
    };
    let sound_id = body.sound_id.unwrap_or(old.sound_id);
    let enabled = body.enabled.map_or(old.enabled, i64::from);
    let cooldown_seconds = body.cooldown_seconds.unwrap_or(old.cooldown_seconds);
    let permission = body.permission.unwrap_or(old.permission);

    validate_command_fields(&name, &description, sound_id, cooldown_seconds, &permission)?;

    let updated = repo.update_command(
        id,
        &NewCommand {
            name,
            description,
            trigger,
            sound_id,
            enabled,
            cooldown_seconds,
            permission,
        },
    )?;
    if let Ok(val) = serde_json::to_value(&updated) {
        state.broadcast("command.updated", val);
    }
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/api/commands/{id}",
    params(("id" = i64, Path, description = "Command ID")),
    responses((status = 200, body = OkResponse))
)]
pub async fn delete_command(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<OkResponse>> {
    validate_positive_id(id)?;
    let repo = SoundboardRepository::new(state.db.clone());
    repo.delete_command(id)?;
    state.broadcast("command.deleted", json!({ "id": id }));
    Ok(Json(OkResponse { ok: true }))
}

fn validate_positive_id(id: i64) -> AppResult<()> {
    if id <= 0 {
        return Err(AppError::bad_request("ID inválido"));
    }
    Ok(())
}

fn validate_command_fields(
    name: &str,
    description: &str,
    sound_id: i64,
    cooldown_seconds: i64,
    permission: &str,
) -> AppResult<()> {
    if name.is_empty() || name.len() > 100 {
        return Err(AppError::bad_request("Nome do comando inválido"));
    }
    if description.len() > 500 {
        return Err(AppError::bad_request("Descrição excede 500 caracteres"));
    }
    validate_positive_id(sound_id)?;
    if !(0..=86_400).contains(&cooldown_seconds) {
        return Err(AppError::bad_request(
            "Cooldown fora do intervalo permitido",
        ));
    }
    if permission != "everyone" && permission != "admin" {
        return Err(AppError::bad_request("Permissão inválida"));
    }
    Ok(())
}
