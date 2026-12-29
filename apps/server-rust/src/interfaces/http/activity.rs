//! Scoped public HTTP routes for the official Discord Activity viewer.
//!
//! Strictly isolated from admin `sid` cookie authentication and administrative APIs:
//! - Disabled by default unless `DISCORD_ACTIVITY_ENABLED=true` with client credentials.
//! - Authenticates viewers via server-side Discord `OAuth2` code exchange, live Gateway
//!   voice-channel participant verification, and revocable short-lived HMAC-SHA256 tokens
//!   scoped to `(jti, userId, guildId, channelId, instanceId)`.
//! - Accepts viewer tokens ONLY via `Authorization: Bearer` header (never in URL query
//!   strings, avoiding exposure in browser history, proxy logs, or diagnostics).
//! - Supports token rotation (`POST /api/activity/refresh`) for broadcasts longer than
//!   15 minutes and explicit revocation (`POST /api/activity/revoke`).
//! - Streams live `video/webm; codecs="vp8, opus"` directly from the shared `LiveWebmStream`
//!   without duplicate transcoding or Songbird audio duplication.

use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::domain::history::MediaTarget;
use crate::infrastructure::discord::activity_auth::{
    ActivityViewerClaims, VIEWER_TOKEN_TTL_SECS, unix_now_secs, validate_snowflake,
};
use crate::infrastructure::media::webm_stream::{LiveWebmSubscription, WebmStreamMetrics};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/activity/config", get(get_activity_config))
        .route("/api/activity/token", post(exchange_activity_token))
        .route("/api/activity/refresh", post(refresh_activity_token))
        .route("/api/activity/revoke", post(revoke_activity_token))
        .route("/api/activity/session", get(get_activity_session))
        .route("/api/activity/stream", get(stream_activity_media))
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityConfigResponse {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityTokenExchangeRequest {
    pub code: String,
    pub guild_id: String,
    pub channel_id: String,
    pub instance_id: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityViewerUser {
    pub id: String,
    pub username: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityScope {
    pub guild_id: String,
    pub channel_id: String,
    pub instance_id: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityTokenExchangeResponse {
    pub access_token: String,
    pub viewer_token: String,
    pub expires_in: u64,
    pub user: ActivityViewerUser,
    pub scope: ActivityScope,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivityTokenRefreshResponse {
    pub viewer_token: String,
    pub expires_in: u64,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySessionResponse {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: String,
    pub position: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub viewers: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_metrics: Option<WebmStreamMetrics>,
}

#[derive(Debug, Deserialize)]
struct DiscordOAuthTokenResponse {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct DiscordUserMeResponse {
    id: String,
    username: String,
    #[serde(default)]
    global_name: Option<String>,
}

fn signing_secret(state: &AppState) -> AppResult<Vec<u8>> {
    let cfg = state.env.discord_activity.as_ref().ok_or_else(|| {
        AppError::service_unavailable("Discord Activity desativada neste servidor")
    })?;
    let mut secret = Vec::new();
    secret.extend_from_slice(b"pentelho-discord-activity-v2:");
    secret.extend_from_slice(cfg.client_secret().as_bytes());
    if !state.env.jwt_secret.is_empty() {
        secret.push(b':');
        secret.extend_from_slice(state.env.jwt_secret.as_bytes());
    }
    Ok(secret)
}

fn extract_bearer_token(headers: &HeaderMap) -> AppResult<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| {
            raw.strip_prefix("Bearer ")
                .or_else(|| raw.strip_prefix("bearer "))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::unauthorized("Token Bearer da Discord Activity ausente"))
}

fn extract_and_authorize_viewer(
    state: &AppState,
    headers: &HeaderMap,
) -> AppResult<ActivityViewerClaims> {
    let secret = signing_secret(state)?;
    let token = extract_bearer_token(headers)?;
    let claims = state
        .discord_video
        .sessions()
        .verify_active_session(token, &secret)?;

    let user_id = validate_snowflake(&claims.user_id, "userId")?;
    let guild_id = validate_snowflake(&claims.guild_id, "guildId")?;
    let channel_id = validate_snowflake(&claims.channel_id, "channelId")?;

    // Re-verify live voice-channel membership on every request (prevents stale/cross-channel access).
    state
        .discord
        .verify_voice_participant(guild_id, channel_id, user_id)?;
    state.discord_video.verify_or_bind_scope(
        &claims.guild_id,
        &claims.channel_id,
        &claims.instance_id,
    )?;

    Ok(claims)
}

#[utoipa::path(
    get,
    path = "/api/activity/config",
    responses((status = 200, body = ActivityConfigResponse))
)]
pub async fn get_activity_config(State(state): State<AppState>) -> Json<ActivityConfigResponse> {
    match state.env.discord_activity.as_ref() {
        Some(cfg) => Json(ActivityConfigResponse {
            enabled: true,
            client_id: Some(cfg.client_id().to_owned()),
        }),
        None => Json(ActivityConfigResponse {
            enabled: false,
            client_id: None,
        }),
    }
}

#[utoipa::path(
    post,
    path = "/api/activity/token",
    request_body = ActivityTokenExchangeRequest,
    responses(
        (status = 200, body = ActivityTokenExchangeResponse),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody),
        (status = 503, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn exchange_activity_token(
    State(state): State<AppState>,
    Json(body): Json<ActivityTokenExchangeRequest>,
) -> AppResult<Json<ActivityTokenExchangeResponse>> {
    let cfg = state.env.discord_activity.as_ref().ok_or_else(|| {
        AppError::service_unavailable("Discord Activity desativada neste servidor")
    })?;
    let code = body.code.trim();
    if code.is_empty() || code.len() > 256 {
        return Err(AppError::bad_request("Código OAuth2 do Discord inválido"));
    }
    let instance_id = body.instance_id.trim();
    if instance_id.is_empty() || instance_id.len() > 128 {
        return Err(AppError::bad_request("instanceId da Activity inválido"));
    }
    let guild_id = validate_snowflake(&body.guild_id, "guildId")?;
    let channel_id = validate_snowflake(&body.channel_id, "channelId")?;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|_| AppError::service_unavailable("Falha ao inicializar cliente HTTP OAuth2"))?;

    let token_res = client
        .post("https://discord.com/api/oauth2/token")
        .form(&[
            ("client_id", cfg.client_id()),
            ("client_secret", cfg.client_secret()),
            ("grant_type", "authorization_code"),
            ("code", code),
        ])
        .send()
        .await
        .map_err(|_| {
            AppError::service_unavailable("Falha ao autenticar código OAuth2 com o Discord")
        })?;

    if !token_res.status().is_success() {
        return Err(AppError::unauthorized(
            "Discord rejeitou a troca de código OAuth2 da Activity",
        ));
    }
    let oauth: DiscordOAuthTokenResponse = token_res
        .json()
        .await
        .map_err(|_| AppError::service_unavailable("Resposta OAuth2 inválida do Discord"))?;

    let user_res = client
        .get("https://discord.com/api/users/@me")
        .bearer_auth(&oauth.access_token)
        .send()
        .await
        .map_err(|_| {
            AppError::service_unavailable("Falha ao verificar identidade do usuário Discord")
        })?;
    if !user_res.status().is_success() {
        return Err(AppError::unauthorized(
            "Não foi possível verificar a identidade do usuário Discord",
        ));
    }
    let me: DiscordUserMeResponse = user_res
        .json()
        .await
        .map_err(|_| AppError::service_unavailable("Resposta de identidade inválida do Discord"))?;
    let user_id = validate_snowflake(&me.id, "userId")?;

    // Verify real voice-channel participation against live Discord Gateway state (fail-closed).
    state
        .discord
        .verify_voice_participant(guild_id, channel_id, user_id)?;
    state.discord_video.verify_or_bind_scope(
        &guild_id.to_string(),
        &channel_id.to_string(),
        instance_id,
    )?;

    let display_name = me
        .global_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(me.username);
    let claims = ActivityViewerClaims {
        jti: Uuid::new_v4().to_string(),
        user_id: me.id.clone(),
        username: display_name.clone(),
        guild_id: guild_id.to_string(),
        channel_id: channel_id.to_string(),
        instance_id: instance_id.to_owned(),
        exp: unix_now_secs().saturating_add(VIEWER_TOKEN_TTL_SECS),
    };
    let secret = signing_secret(&state)?;
    let (issued, viewer_token) = state
        .discord_video
        .sessions()
        .issue_session(claims, &secret)?;

    Ok(Json(ActivityTokenExchangeResponse {
        access_token: oauth.access_token,
        viewer_token,
        expires_in: VIEWER_TOKEN_TTL_SECS,
        user: ActivityViewerUser {
            id: me.id,
            username: display_name,
        },
        scope: ActivityScope {
            guild_id: issued.guild_id,
            channel_id: issued.channel_id,
            instance_id: issued.instance_id,
        },
    }))
}

#[utoipa::path(
    post,
    path = "/api/activity/refresh",
    responses(
        (status = 200, body = ActivityTokenRefreshResponse),
        (status = 401, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn refresh_activity_token(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<ActivityTokenRefreshResponse>> {
    let _claims = extract_and_authorize_viewer(&state, &headers)?;
    let secret = signing_secret(&state)?;
    let old_token = extract_bearer_token(&headers)?;
    let (_rotated, viewer_token) = state
        .discord_video
        .sessions()
        .rotate_session(old_token, &secret)?;

    Ok(Json(ActivityTokenRefreshResponse {
        viewer_token,
        expires_in: VIEWER_TOKEN_TTL_SECS,
    }))
}

#[utoipa::path(
    post,
    path = "/api/activity/revoke",
    responses(
        (status = 200, body = OkResponse),
        (status = 401, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn revoke_activity_token(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<OkResponse>> {
    let secret = signing_secret(&state)?;
    let token = extract_bearer_token(&headers)?;
    if let Ok(claims) = state
        .discord_video
        .sessions()
        .verify_active_session(token, &secret)
    {
        state.discord_video.sessions().revoke_jti(&claims.jti);
    }
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    get,
    path = "/api/activity/session",
    responses(
        (status = 200, body = ActivitySessionResponse),
        (status = 401, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn get_activity_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Json<ActivitySessionResponse>> {
    let _claims = extract_and_authorize_viewer(&state, &headers)?;
    let status = state.video_player.status();
    let discord_session = state.discord_video.active_session();
    let is_discord_active =
        status.target == Some(MediaTarget::Discord) && discord_session.is_some();

    let state_label = if is_discord_active {
        serde_json::to_value(status.state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_ascii_lowercase))
            .unwrap_or_else(|| "idle".to_owned())
    } else {
        "idle".to_owned()
    };

    Ok(Json(ActivitySessionResponse {
        active: is_discord_active,
        session_id: is_discord_active
            .then(|| discord_session.as_ref().map(|s| s.session_id.clone()))
            .flatten(),
        title: is_discord_active
            .then(|| {
                status
                    .current_video
                    .as_ref()
                    .map(|v| v.title.clone())
                    .or_else(|| discord_session.as_ref().map(|s| s.title.clone()))
            })
            .flatten(),
        state: state_label,
        position: if is_discord_active {
            status.position
        } else {
            0.0
        },
        duration: if is_discord_active {
            status.duration
        } else {
            None
        },
        resolution: status.resolution,
        fps: status.fps,
        bitrate_kbps: status.bitrate_kbps,
        viewers: state.discord_video.viewer_count(),
        stream_url: is_discord_active.then(|| "/api/activity/stream".to_owned()),
        server_metrics: is_discord_active
            .then(|| discord_session.as_ref().map(|s| s.media_stream.metrics()))
            .flatten(),
    }))
}

#[utoipa::path(
    get,
    path = "/api/activity/stream",
    responses(
        (status = 200, description = "Live VP8+Opus WebM stream for Discord Activity viewers"),
        (status = 401, body = crate::shared::error::ErrorBody),
        (status = 403, body = crate::shared::error::ErrorBody),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn stream_activity_media(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let _claims = extract_and_authorize_viewer(&state, &headers)?;
    let Some((session_id, subscription)) = state.discord_video.subscribe_stream() else {
        return Err(AppError::not_found(
            "Nenhuma transmissão de vídeo ativa para o Discord no momento",
        ));
    };

    state.video_player.refresh_viewer_counts(&state).await;
    Ok(build_live_webm_response(&state, &session_id, subscription))
}

/// Shared zero-polling HTTP `video/webm; codecs="vp8, opus"` streaming response builder
/// reused by both Discord Activity (`/api/activity/stream`) and the private admin preview
/// (`/api/now-playing/video/stream`).
pub fn build_live_webm_response(
    state: &AppState,
    session_id: &str,
    mut subscription: LiveWebmSubscription,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    let cleanup_state = state.clone();
    let log_session_id = session_id.to_owned();

    tokio::spawn(async move {
        let init = Bytes::copy_from_slice(&subscription.init_segment);
        if tx.send(Ok(init)).await.is_err() {
            drop(subscription);
            cleanup_state
                .video_player
                .refresh_viewer_counts(&cleanup_state)
                .await;
            return;
        }
        for chunk in &subscription.gop_chunks {
            if tx.send(Ok(Bytes::copy_from_slice(chunk))).await.is_err() {
                drop(subscription);
                cleanup_state
                    .video_player
                    .refresh_viewer_counts(&cleanup_state)
                    .await;
                return;
            }
        }

        loop {
            match subscription.receiver.recv().await {
                Ok(chunk) => {
                    if chunk.is_empty() {
                        break;
                    }
                    if tx.send(Ok(Bytes::copy_from_slice(&chunk))).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(
                        session_id = %log_session_id,
                        skipped,
                        "live WebM viewer lagged; skipping ahead to stay live"
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }

        drop(subscription);
        cleanup_state
            .video_player
            .refresh_viewer_counts(&cleanup_state)
            .await;
    });

    let mut response = Response::new(Body::from_stream(MpscWebmStream(rx)));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("video/webm; codecs=\"vp8, opus\""),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
        .headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    if let Ok(val) = HeaderValue::from_str(session_id) {
        response.headers_mut().insert("x-media-session-id", val);
    }
    response
}

struct MpscWebmStream(mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl Stream for MpscWebmStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}
