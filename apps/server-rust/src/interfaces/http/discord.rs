use std::num::NonZeroU64;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::infrastructure::discord::DiscordStatus;
use crate::shared::error::{AppError, AppResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/discord/status", get(get_status))
        .route("/api/discord/join", post(join_channel))
        .route("/api/discord/leave", post(leave_channel))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscordJoinBody {
    pub guild_id: String,
    pub channel_id: String,
}

#[utoipa::path(
    get,
    path = "/api/discord/status",
    responses((status = 200, body = DiscordStatus))
)]
pub async fn get_status(State(state): State<AppState>) -> Json<DiscordStatus> {
    Json(state.discord.status())
}

#[utoipa::path(
    post,
    path = "/api/discord/join",
    request_body = DiscordJoinBody,
    responses((status = 200, body = DiscordStatus))
)]
pub async fn join_channel(
    State(state): State<AppState>,
    Json(body): Json<DiscordJoinBody>,
) -> AppResult<Json<DiscordStatus>> {
    let guild_id = body
        .guild_id
        .trim()
        .parse::<NonZeroU64>()
        .map_err(|_| AppError::bad_request("guildId do Discord inválido"))?;
    let channel_id = body
        .channel_id
        .trim()
        .parse::<NonZeroU64>()
        .map_err(|_| AppError::bad_request("channelId do Discord inválido"))?;
    let status = state
        .discord
        .join_channel(&state, guild_id, channel_id)
        .await?;
    Ok(Json(status))
}

#[utoipa::path(
    post,
    path = "/api/discord/leave",
    responses((status = 200, body = DiscordStatus))
)]
pub async fn leave_channel(State(state): State<AppState>) -> AppResult<Json<DiscordStatus>> {
    let status = state.discord.leave_channel(&state).await?;
    Ok(Json(status))
}
