use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::config::settings::{ApplicationSettings, AutoChannelSettings};
use crate::shared::error::AppResult;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSnapshot {
    #[serde(flatten)]
    pub app: ApplicationSettings,
    pub host: String,
    pub port: u16,
    pub max_upload_mb: u32,
    pub max_duration_seconds: u32,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatchRequest {
    pub bot_name: Option<String>,
    pub channel: Option<String>,
    pub volume: Option<u8>,
    pub music_volume: Option<u8>,
    pub prefix: Option<String>,
    pub tts_enabled: Option<bool>,
    pub tts_provider: Option<String>,
    pub tts_language: Option<String>,
    pub music_enabled: Option<bool>,
    pub youtube_enabled: Option<bool>,
    pub youtube_music_enabled: Option<bool>,
    pub spotify_enabled: Option<bool>,
    pub spotify_market: Option<String>,
    pub torrent_enabled: Option<bool>,
    pub video_enabled: Option<bool>,
    pub video_local_enabled: Option<bool>,
    pub video_youtube_enabled: Option<bool>,
    pub video_max_storage_size_gb: Option<u32>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub max_upload_mb: Option<u32>,
    pub max_duration_seconds: Option<u32>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .route(
            "/api/auto-channel/settings",
            get(get_auto_channel_settings).patch(patch_auto_channel_settings),
        )
        .route("/api/auto-channel/status", get(get_auto_channel_status))
}

fn build_snapshot(state: &AppState) -> SettingsSnapshot {
    let app = state.settings.application();
    let op = state.settings.operational();
    let conn = state.settings.connection();

    let host = conn
        .host
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| state.env.ts_host.clone());
    let port = conn.port.unwrap_or(state.env.ts_port);

    SettingsSnapshot {
        app,
        host,
        port,
        max_upload_mb: op.max_upload_size_mb,
        max_duration_seconds: op.max_audio_duration_seconds,
    }
}

#[utoipa::path(
    get,
    path = "/api/settings",
    responses((status = 200, body = SettingsSnapshot))
)]
pub async fn get_settings(State(state): State<AppState>) -> Json<SettingsSnapshot> {
    Json(build_snapshot(&state))
}

#[utoipa::path(
    patch,
    path = "/api/settings",
    request_body = SettingsPatchRequest,
    responses(
        (status = 200, body = SettingsSnapshot),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn patch_settings(
    State(state): State<AppState>,
    Json(patch): Json<SettingsPatchRequest>,
) -> AppResult<Json<SettingsSnapshot>> {
    let mut next = state.settings.application();
    apply_app_patch(&mut next, &patch);
    let next_volume = next.volume;
    let next_music_volume = next.music_volume;
    state.settings.update_application(next)?;

    if patch.volume.is_some() {
        let volume = state.playback.set_volume(next_volume);
        state.broadcast("playback.volume.changed", serde_json::json!(volume));
    }
    if patch.music_volume.is_some() {
        let volume = state.playback.set_music_volume(next_music_volume);
        state.broadcast("playback.music_volume.changed", serde_json::json!(volume));
    }

    if patch.max_upload_mb.is_some() || patch.max_duration_seconds.is_some() {
        state
            .settings
            .update_operational(patch.max_upload_mb, patch.max_duration_seconds)?;
    }
    if patch.host.is_some() || patch.port.is_some() {
        state.settings.update_connection(patch.host, patch.port)?;
    }

    let snapshot = build_snapshot(&state);
    if let Ok(val) = serde_json::to_value(&snapshot) {
        state.broadcast("settings.updated", val);
    }
    Ok(Json(snapshot))
}

fn apply_app_patch(target: &mut ApplicationSettings, patch: &SettingsPatchRequest) {
    if let Some(v) = &patch.bot_name {
        target.bot_name.clone_from(v);
    }
    if let Some(v) = &patch.channel {
        target.channel.clone_from(v);
    }
    if let Some(v) = patch.volume {
        target.volume = v;
    }
    if let Some(v) = patch.music_volume {
        target.music_volume = v;
    }
    if let Some(v) = &patch.prefix {
        target.prefix.clone_from(v);
    }
    if let Some(v) = patch.tts_enabled {
        target.tts_enabled = v;
    }
    if let Some(v) = &patch.tts_provider {
        target.tts_provider.clone_from(v);
    }
    if let Some(v) = &patch.tts_language {
        target.tts_language.clone_from(v);
    }
    if let Some(v) = patch.music_enabled {
        target.music_enabled = v;
    }
    if let Some(v) = patch.youtube_enabled {
        target.youtube_enabled = v;
    }
    if let Some(v) = patch.youtube_music_enabled {
        target.youtube_music_enabled = v;
    }
    if let Some(v) = patch.spotify_enabled {
        target.spotify_enabled = v;
    }
    if let Some(v) = &patch.spotify_market {
        target.spotify_market.clone_from(v);
    }
    if let Some(v) = patch.torrent_enabled {
        target.torrent_enabled = v;
    }
    if let Some(v) = patch.video_enabled {
        target.video_enabled = v;
    }
    if let Some(v) = patch.video_local_enabled {
        target.video_local_enabled = v;
    }
    if let Some(v) = patch.video_youtube_enabled {
        target.video_youtube_enabled = v;
    }
    if let Some(v) = patch.video_max_storage_size_gb {
        target.video_max_storage_size_gb = v;
    }
}

#[utoipa::path(
    get,
    path = "/api/auto-channel/settings",
    responses((status = 200, body = AutoChannelSettings))
)]
pub async fn get_auto_channel_settings(State(state): State<AppState>) -> Json<AutoChannelSettings> {
    Json(state.settings.auto_channel())
}

#[utoipa::path(
    patch,
    path = "/api/auto-channel/settings",
    request_body = AutoChannelSettings,
    responses(
        (status = 200, body = AutoChannelSettings),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn patch_auto_channel_settings(
    State(state): State<AppState>,
    Json(input): Json<AutoChannelSettings>,
) -> AppResult<Json<AutoChannelSettings>> {
    let updated = state.settings.update_auto_channel(input)?;
    let bot = state.teamspeak.status();
    state.auto_channel.apply_settings(&updated, bot.connected);
    let own_uid = state.teamspeak.own_uid();
    let snapshot = state.auto_channel.status_with_client_id(
        &updated,
        bot.connected,
        bot.channel_id,
        own_uid.as_deref(),
        state.teamspeak.client_id(),
    );
    if let Ok(val) = serde_json::to_value(&snapshot) {
        state.broadcast("auto_channel.status", val);
    }
    Ok(Json(updated))
}

#[utoipa::path(
    get,
    path = "/api/auto-channel/status",
    responses((status = 200, body = crate::domain::auto_channel::AutoChannelStatusSnapshot))
)]
pub async fn get_auto_channel_status(
    State(state): State<AppState>,
) -> Json<crate::domain::auto_channel::AutoChannelStatusSnapshot> {
    let cfg = state.settings.auto_channel();
    let bot = state.teamspeak.status();
    let own_uid = state.teamspeak.own_uid();
    Json(state.auto_channel.status_with_client_id(
        &cfg,
        bot.connected,
        bot.channel_id,
        own_uid.as_deref(),
        state.teamspeak.client_id(),
    ))
}
