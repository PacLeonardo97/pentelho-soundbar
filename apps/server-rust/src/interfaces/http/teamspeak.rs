use axum::body::Body;
use axum::extract::{Multipart, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::infrastructure::teamspeak::avatar::{
    load_bot_avatar, reset_bot_avatar, save_bot_avatar, upload_bot_avatar,
};
use crate::infrastructure::teamspeak::client::{BotStatus, TsChannel, TsUser, avatar_md5_hex};
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BotAvatarResponse {
    pub md5: String,
    pub bytes: usize,
    pub custom: bool,
    pub synced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BotStatusResponse {
    #[serde(flatten)]
    pub status: BotStatus,
    pub uptime_seconds: f64,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct JoinChannelRequest {
    pub channel_id: String,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/bot/status", get(bot_status))
        .route("/api/bot/connect", post(bot_connect))
        .route("/api/bot/disconnect", post(bot_disconnect))
        .route("/api/bot/reconnect", post(bot_reconnect))
        .route("/api/bot/join", post(bot_join))
        .route("/api/bot/leave", post(bot_leave))
        .route(
            "/api/bot/avatar",
            get(get_bot_avatar)
                .post(update_bot_avatar)
                .delete(delete_bot_avatar),
        )
        .route("/api/teamspeak/channels", get(list_channels))
        .route("/api/teamspeak/users", get(list_users))
}

#[utoipa::path(
    get,
    path = "/api/bot/status",
    responses((status = 200, body = BotStatusResponse))
)]
pub async fn bot_status(State(state): State<AppState>) -> Json<BotStatusResponse> {
    Json(BotStatusResponse {
        status: state.teamspeak.status(),
        uptime_seconds: state.teamspeak.uptime_seconds(),
    })
}

#[utoipa::path(
    post,
    path = "/api/bot/connect",
    responses((status = 200, body = BotStatus))
)]
pub async fn bot_connect(State(state): State<AppState>) -> AppResult<Json<BotStatus>> {
    let conn = state.settings.connection();
    let app_cfg = state.settings.application();
    let host = conn
        .host
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| state.env.ts_host.clone());
    let port = conn.port.unwrap_or(state.env.ts_port);

    let status = match state
        .teamspeak
        .connect(
            &state.env,
            &host,
            port,
            &app_cfg.bot_name,
            app_cfg.channel.trim(),
        )
        .await
    {
        Ok(status) => status,
        Err(err) if !app_cfg.channel.trim().is_empty() => {
            tracing::warn!(
                configured_channel = %app_cfg.channel,
                error = %err,
                "bot_connect failed with configured default channel; retrying with server default channel"
            );
            state
                .teamspeak
                .connect(&state.env, &host, port, &app_cfg.bot_name, "")
                .await?
        }
        Err(err) => return Err(err),
    };
    state.auto_channel.manual_connect();
    let _ = state.media_video.reattach_adapter("teamspeak");
    if let Ok(val) = serde_json::to_value(&status) {
        state.broadcast("bot.connected", val);
    }
    broadcast_auto_channel_status(&state);
    Ok(Json(status))
}

#[utoipa::path(
    post,
    path = "/api/bot/disconnect",
    responses((status = 200, body = BotStatus))
)]
pub async fn bot_disconnect(State(state): State<AppState>) -> Json<BotStatus> {
    state.auto_channel.manual_disconnect();
    state.teamspeak_video.on_teamspeak_disconnected().await;
    let status = state.teamspeak.disconnect().await;
    if let Ok(val) = serde_json::to_value(&status) {
        state.broadcast("bot.disconnected", val);
    }
    broadcast_auto_channel_status(&state);
    Json(status)
}

#[utoipa::path(
    post,
    path = "/api/bot/reconnect",
    responses((status = 200, body = BotStatus))
)]
pub async fn bot_reconnect(State(state): State<AppState>) -> AppResult<Json<BotStatus>> {
    let _ = state.teamspeak.disconnect().await;
    bot_connect(State(state)).await
}

#[utoipa::path(
    post,
    path = "/api/bot/join",
    request_body = JoinChannelRequest,
    responses(
        (status = 200, body = BotStatus),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn bot_join(
    State(state): State<AppState>,
    Json(body): Json<JoinChannelRequest>,
) -> AppResult<Json<BotStatus>> {
    if body.channel_id.is_empty() || !body.channel_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::bad_request("channelId deve ser numérico"));
    }
    let status = state.teamspeak.join_channel(&body.channel_id).await?;
    state.auto_channel.manual_join_channel(&body.channel_id);
    state.broadcast("bot.channel.changed", json!(status));
    broadcast_auto_channel_status(&state);
    Ok(Json(status))
}

#[utoipa::path(
    post,
    path = "/api/bot/leave",
    responses(
        (status = 200, body = BotStatus),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn bot_leave(State(state): State<AppState>) -> AppResult<Json<BotStatus>> {
    let default_channel = state.settings.application().channel;
    let ignored = state.settings.auto_channel().ignored_channels;
    let home = crate::domain::auto_channel::resolve_home_channel(
        &state.teamspeak.channels(),
        &default_channel,
        &ignored,
    )
    .ok_or_else(|| AppError::conflict("Nenhum canal disponível para retorno"))?;
    let status = state.teamspeak.join_channel(&home.id).await?;
    state.broadcast("bot.channel.changed", json!(status));
    broadcast_auto_channel_status(&state);
    Ok(Json(status))
}

#[utoipa::path(
    get,
    path = "/api/bot/avatar",
    responses((status = 200, description = "Current bot avatar image"))
)]
pub async fn get_bot_avatar(State(state): State<AppState>) -> AppResult<Response> {
    let (bytes, mime, custom) = load_bot_avatar(&state.env.storage.data_root);
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(
        header::HeaderName::from_static("x-avatar-custom"),
        HeaderValue::from_static(if custom { "true" } else { "false" }),
    );
    Ok(response)
}

#[utoipa::path(
    post,
    path = "/api/bot/avatar",
    responses((status = 200, body = BotAvatarResponse))
)]
pub async fn update_bot_avatar(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> AppResult<Json<BotAvatarResponse>> {
    let mut uploaded: Option<Vec<u8>> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| AppError::bad_request(format!("Upload multipart inválido: {err}")))?
    {
        let name = field.name().unwrap_or("");
        if name == "avatar" || name == "file" || uploaded.is_none() {
            let data = field
                .bytes()
                .await
                .map_err(|err| AppError::bad_request(format!("Falha ao ler arquivo: {err}")))?;
            if !data.is_empty() {
                uploaded = Some(data.to_vec());
                break;
            }
        }
    }

    let bytes =
        uploaded.ok_or_else(|| AppError::bad_request("Envie uma imagem no campo avatar"))?;
    let _mime = save_bot_avatar(&state.env.storage.data_root, &bytes)?;
    let md5 = avatar_md5_hex(&bytes);
    let (synced, mode, warning) = sync_avatar_to_teamspeak(&state).await;

    let res = BotAvatarResponse {
        md5,
        bytes: bytes.len(),
        custom: true,
        synced,
        mode,
        warning,
    };
    state.broadcast("bot.avatar.updated", json!(res));
    Ok(Json(res))
}

#[utoipa::path(
    delete,
    path = "/api/bot/avatar",
    responses((status = 200, body = BotAvatarResponse))
)]
pub async fn delete_bot_avatar(
    State(state): State<AppState>,
) -> AppResult<Json<BotAvatarResponse>> {
    reset_bot_avatar(&state.env.storage.data_root)?;
    let (bytes, _mime, custom) = load_bot_avatar(&state.env.storage.data_root);
    let md5 = avatar_md5_hex(&bytes);
    let (synced, mode, warning) = sync_avatar_to_teamspeak(&state).await;

    let res = BotAvatarResponse {
        md5,
        bytes: bytes.len(),
        custom,
        synced,
        mode,
        warning,
    };
    state.broadcast("bot.avatar.updated", json!(res));
    Ok(Json(res))
}

async fn sync_avatar_to_teamspeak(state: &AppState) -> (bool, Option<String>, Option<String>) {
    if !state.teamspeak.status().connected {
        return (false, None, None);
    }
    match upload_bot_avatar(&state.teamspeak, &state.env.storage.data_root).await {
        Ok(result) => (true, Some(result.mode), None),
        Err(err) => {
            tracing::warn!(error = %err, "saved bot avatar locally, but TS upload failed");
            (false, None, Some(err.to_string()))
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/teamspeak/channels",
    responses((status = 200, body = Vec<TsChannel>))
)]
pub async fn list_channels(State(state): State<AppState>) -> Json<Vec<TsChannel>> {
    Json(state.teamspeak.channels())
}

#[utoipa::path(
    get,
    path = "/api/teamspeak/users",
    responses((status = 200, body = Vec<TsUser>))
)]
pub async fn list_users(State(state): State<AppState>) -> Json<Vec<TsUser>> {
    Json(state.teamspeak.users())
}

fn broadcast_auto_channel_status(state: &AppState) {
    let cfg = state.settings.auto_channel();
    let bot = state.teamspeak.status();
    let own_uid = state.teamspeak.own_uid();
    let snapshot = state.auto_channel.status_with_client_id(
        &cfg,
        bot.connected,
        bot.channel_id,
        own_uid.as_deref(),
        state.teamspeak.client_id(),
    );
    if let Ok(val) = serde_json::to_value(&snapshot) {
        state.broadcast("auto_channel.status", val);
    }
}
