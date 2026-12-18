use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::now_playing::{AudioSubscribeError, LiveAudioChunk, OggOpusMuxer};
use crate::infrastructure::media::webrtc_publisher::IceConfig;
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};

const MAX_SDP_BYTES: usize = 65_536;
const MAX_ICE_CANDIDATE_BYTES: usize = 4_096;
const LISTENER_STREAM_QUEUE_CAPACITY: usize = 32;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingStreamQuery {
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BrowserIceServer {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BrowserVideoOfferResponse {
    pub session_id: String,
    pub viewer_id: String,
    pub sdp: String,
    #[serde(default)]
    pub ice_servers: Vec<BrowserIceServer>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BrowserVideoAnswerRequest {
    pub viewer_id: String,
    pub sdp: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BrowserVideoIceRequest {
    pub viewer_id: String,
    pub candidate: String,
    pub sdp_mid: Option<String>,
    pub sdp_mline_index: Option<u16>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/now-playing/stream", get(stream_now_playing_audio))
        .route("/api/now-playing/video/offer", post(create_video_offer))
        .route("/api/now-playing/video/answer", post(apply_video_answer))
        .route("/api/now-playing/video/ice", post(add_video_ice_candidate))
        .route(
            "/api/now-playing/video/viewers/{viewer_id}",
            delete(remove_video_viewer),
        )
}

fn browser_ice_servers(ice: &IceConfig) -> Vec<BrowserIceServer> {
    let mut servers = Vec::new();
    let stun = ice.stun_url.trim();
    if !stun.is_empty() {
        servers.push(BrowserIceServer {
            urls: vec![stun.to_owned()],
            username: None,
            credential: None,
        });
    }
    let turn = ice.turn_url.trim();
    if !turn.is_empty() {
        servers.push(BrowserIceServer {
            urls: vec![turn.to_owned()],
            username: (!ice.turn_username.is_empty()).then(|| ice.turn_username.clone()),
            credential: (!ice.turn_password.is_empty()).then(|| ice.turn_password.clone()),
        });
    }
    servers
}

#[utoipa::path(
    get,
    path = "/api/now-playing/stream",
    params(
        ("sessionId" = Option<String>, Query, description = "Optional active audio session ID to bind to")
    ),
    responses(
        (status = 200, description = "Live Ogg/Opus audio stream (audio/ogg; codecs=opus)"),
        (status = 409, body = crate::shared::error::ErrorBody),
        (status = 503, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn stream_now_playing_audio(
    State(state): State<AppState>,
    Query(query): Query<NowPlayingStreamQuery>,
) -> AppResult<Response> {
    let (session_id, mut broadcast_rx, listener_guard) = state
        .now_playing
        .subscribe_audio(query.session_id.as_deref())
        .map_err(|err| match err {
            AudioSubscribeError::NoActiveAudio => {
                AppError::conflict("Nenhum áudio ativo no momento")
            }
            AudioSubscribeError::SessionMismatch => {
                AppError::conflict("Sessão de áudio encerrada ou substituída")
            }
            AudioSubscribeError::TooManyListeners { max } => AppError::service_unavailable(
                format!("Limite máximo de {max} ouvintes simultâneos atingido"),
            ),
        })?;

    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(LISTENER_STREAM_QUEUE_CAPACITY);
    let serial = session_serial(&session_id);
    let task_session_id = session_id.clone();

    tokio::spawn(async move {
        let _guard = listener_guard;
        let mut muxer = OggOpusMuxer::new(serial);
        if tx
            .send(Ok(Bytes::from(muxer.header_pages())))
            .await
            .is_err()
        {
            return;
        }

        loop {
            match broadcast_rx.recv().await {
                Ok(LiveAudioChunk::OpusFrame {
                    session_id: frame_sid,
                    data,
                }) => {
                    if frame_sid.as_ref() != task_session_id {
                        let _ = tx.send(Ok(Bytes::from(muxer.eos_page()))).await;
                        break;
                    }
                    let page = muxer.frame_page(&data);
                    if tx.send(Ok(Bytes::from(page))).await.is_err() {
                        break;
                    }
                }
                Ok(LiveAudioChunk::EndOfSession {
                    session_id: ended_sid,
                }) => {
                    if ended_sid.as_ref() == task_session_id {
                        let _ = tx.send(Ok(Bytes::from(muxer.eos_page()))).await;
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::debug!(
                        session_id = %task_session_id,
                        skipped,
                        "browser audio listener lagged; skipping old frames to stay live"
                    );
                }
                Err(broadcast::error::RecvError::Closed) => {
                    let _ = tx.send(Ok(Bytes::from(muxer.eos_page()))).await;
                    break;
                }
            }
        }
    });

    let mut response = Response::new(Body::from_stream(MpscByteStream(rx)));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("audio/ogg; codecs=opus"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(val) = HeaderValue::from_str(&session_id) {
        headers.insert(HeaderName::from_static("x-now-playing-session"), val);
    }
    Ok(response)
}

#[utoipa::path(
    post,
    path = "/api/now-playing/video/offer",
    responses(
        (status = 200, body = BrowserVideoOfferResponse),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn create_video_offer(
    State(state): State<AppState>,
) -> AppResult<Json<BrowserVideoOfferResponse>> {
    let (session_id, viewer_id, sdp) = state.video_player.create_browser_offer(&state).await?;
    let ice_servers = browser_ice_servers(&IceConfig::from_env(&state.env));
    Ok(Json(BrowserVideoOfferResponse {
        session_id,
        viewer_id: viewer_id.to_string(),
        sdp,
        ice_servers,
    }))
}

#[utoipa::path(
    post,
    path = "/api/now-playing/video/answer",
    request_body = BrowserVideoAnswerRequest,
    responses(
        (status = 200, body = OkResponse),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn apply_video_answer(
    State(state): State<AppState>,
    Json(body): Json<BrowserVideoAnswerRequest>,
) -> AppResult<Json<OkResponse>> {
    let viewer_id = parse_viewer_id(&body.viewer_id)?;
    let sdp = body.sdp.trim();
    if sdp.is_empty() || sdp.len() > MAX_SDP_BYTES {
        return Err(AppError::bad_request("SDP de resposta inválido"));
    }
    state
        .video_player
        .apply_browser_answer(viewer_id, body.sdp)
        .await?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    post,
    path = "/api/now-playing/video/ice",
    request_body = BrowserVideoIceRequest,
    responses(
        (status = 200, body = OkResponse),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 409, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn add_video_ice_candidate(
    State(state): State<AppState>,
    Json(body): Json<BrowserVideoIceRequest>,
) -> AppResult<Json<OkResponse>> {
    let viewer_id = parse_viewer_id(&body.viewer_id)?;
    let candidate = body.candidate.trim();
    if candidate.is_empty() || candidate.len() > MAX_ICE_CANDIDATE_BYTES {
        return Err(AppError::bad_request("Candidato ICE inválido"));
    }
    state
        .video_player
        .add_browser_ice_candidate(
            viewer_id,
            body.candidate,
            body.sdp_mid,
            body.sdp_mline_index,
        )
        .await?;
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    delete,
    path = "/api/now-playing/video/viewers/{viewer_id}",
    params(("viewer_id" = String, Path, description = "Browser WebRTC viewer ID")),
    responses(
        (status = 200, body = OkResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn remove_video_viewer(
    State(state): State<AppState>,
    Path(viewer_id_raw): Path<String>,
) -> AppResult<Json<OkResponse>> {
    let viewer_id = parse_viewer_id(&viewer_id_raw)?;
    let _ = state
        .video_player
        .remove_browser_viewer(&state, viewer_id)
        .await;
    Ok(Json(OkResponse { ok: true }))
}

fn parse_viewer_id(raw: &str) -> AppResult<u64> {
    let trimmed = raw.trim();
    let parsed = trimmed
        .parse::<u64>()
        .map_err(|_| AppError::bad_request("viewerId inválido"))?;
    if parsed == 0 {
        return Err(AppError::bad_request("viewerId inválido"));
    }
    Ok(parsed)
}

fn session_serial(session_id: &str) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in session_id.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    if hash == 0 { 1 } else { hash }
}

struct MpscByteStream(mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl Stream for MpscByteStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_ice_servers_maps_stun_and_turn_config() {
        let empty = IceConfig {
            stun_url: String::new(),
            turn_url: String::new(),
            turn_username: String::new(),
            turn_password: String::new(),
        };
        assert_eq!(browser_ice_servers(&empty).len(), 0);

        let full = IceConfig {
            stun_url: "stun:stun.l.google.com:19302".to_owned(),
            turn_url: "turn:turn.example.org:3478".to_owned(),
            turn_username: "turn-user".to_owned(),
            turn_password: "turn-pass".to_owned(),
        };
        let servers = browser_ice_servers(&full);
        assert_eq!(servers.len(), 2);
        let serialized = serde_json::to_value(&servers).expect("serialize iceServers");
        assert_eq!(
            serialized,
            serde_json::json!([
                { "urls": ["stun:stun.l.google.com:19302"] },
                {
                    "urls": ["turn:turn.example.org:3478"],
                    "username": "turn-user",
                    "credential": "turn-pass"
                }
            ])
        );
    }
}
