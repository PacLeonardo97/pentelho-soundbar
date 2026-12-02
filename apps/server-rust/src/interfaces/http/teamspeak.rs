use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::infrastructure::teamspeak::client::{BotStatus, TsChannel, TsUser};
use crate::shared::error::{AppError, AppResult};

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

    let status = state
        .teamspeak
        .connect(&state.env, &host, port, &app_cfg.bot_name, &app_cfg.channel)
        .await?;
    state.auto_channel.manual_connect();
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
    let home = state
        .teamspeak
        .channels()
        .into_iter()
        .find(|ch| ch.name == default_channel)
        .ok_or_else(|| AppError::conflict("Canal padrão indisponível"))?;
    let status = state.teamspeak.join_channel(&home.id).await?;
    state.broadcast("bot.channel.changed", json!(status));
    broadcast_auto_channel_status(&state);
    Ok(Json(status))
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
    let snapshot =
        state
            .auto_channel
            .status(&cfg, bot.connected, bot.channel_id, own_uid.as_deref());
    if let Ok(val) = serde_json::to_value(&snapshot) {
        state.broadcast("auto_channel.status", val);
    }
}
