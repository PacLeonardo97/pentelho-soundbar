use axum::Router;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use axum_extra::extract::cookie::{Cookie, CookieJar};
use chrono::Utc;
use serde::Serialize;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use crate::app::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct WsEnvelope {
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: serde_json::Value,
    pub at: String,
}

impl WsEnvelope {
    pub fn new(event_type: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            event_type: event_type.into(),
            payload,
            at: Utc::now().to_rfc3339(),
        }
    }
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/ws", get(ws_handler))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    jar: CookieJar,
) -> impl IntoResponse {
    let sid = jar.get("sid").map(Cookie::value);
    let authorized = state.auth.authenticate_cookie(sid).is_ok();
    ws.on_upgrade(move |socket| handle_socket(socket, state, authorized))
}

async fn send_envelope(socket: &mut WebSocket, envelope: &WsEnvelope) -> bool {
    let Ok(text) = serde_json::to_string(envelope) else {
        return true;
    };
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn send_initial_snapshots(socket: &mut WebSocket, state: &AppState) -> bool {
    let bot_status = state.teamspeak.status();
    if !send_envelope(socket, &WsEnvelope::new("bot.status", json!(bot_status))).await {
        return false;
    }

    let ac_cfg = state.settings.auto_channel();
    let own_uid = state.teamspeak.own_uid();
    let ac_status = state.auto_channel.status_with_client_id(
        &ac_cfg,
        bot_status.connected,
        bot_status.channel_id,
        own_uid.as_deref(),
        state.teamspeak.client_id(),
    );
    if !send_envelope(
        socket,
        &WsEnvelope::new("auto_channel.status", json!(ac_status)),
    )
    .await
    {
        return false;
    }

    let video_status = state.video_player.status();
    if let Ok(mut val) = serde_json::to_value(&video_status)
        && let Some(obj) = val.as_object_mut()
    {
        if let Some(s) = obj.get("state").and_then(serde_json::Value::as_str) {
            obj.insert("state".to_owned(), json!(s.to_ascii_lowercase()));
        }
        if !send_envelope(socket, &WsEnvelope::new("video:state", val)).await {
            return false;
        }
    }

    let mut now_playing_snap = state.now_playing.snapshot();
    now_playing_snap.updated_at = Utc::now().to_rfc3339();
    if !send_envelope(
        socket,
        &WsEnvelope::new("now_playing.snapshot", json!(now_playing_snap)),
    )
    .await
    {
        return false;
    }

    let initial_prefetch = WsEnvelope::new(
        "prefetch.status",
        state
            .prefetch
            .telemetry()
            .map_or(serde_json::Value::Null, |t| json!(t)),
    );
    send_envelope(socket, &initial_prefetch).await
}

async fn handle_socket(mut socket: WebSocket, state: AppState, authorized: bool) {
    if !authorized {
        let _ = socket
            .send(Message::Close(Some(CloseFrame {
                code: 1008,
                reason: "unauthorized".into(),
            })))
            .await;
        return;
    }

    let _ws_client_guard = state.diagnostics.ws_client_connected();

    if !send_initial_snapshots(&mut socket, &state).await {
        return;
    }

    let mut rx = state.ws_tx.subscribe();
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Ping(data))) => {
                        if socket.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
            event = rx.recv() => {
                match event {
                    Ok(envelope) => {
                        if let Ok(text) = serde_json::to_string(&envelope) {
                            if socket.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                            state.diagnostics.ws_message_sent();
                        }
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        state.diagnostics.ws_lagged(skipped);
                        tracing::warn!(skipped, "slow websocket client lagged behind broadcast");
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    }
}
