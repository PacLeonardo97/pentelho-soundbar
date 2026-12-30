use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum_extra::extract::cookie::{Cookie, CookieJar};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::app::AppState;

pub const WS_PROTOCOL_VERSION: u8 = 1;
const WS_REPLAY_BUFFER_CAPACITY: usize = 256;
const PROGRESS_COALESCE_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WsTopic {
    Playback,
    Queue,
    History,
    Bot,
    Discord,
    Video,
    Voice,
    Diagnostics,
    Settings,
    System,
}

impl WsTopic {
    pub const ALL: &'static [Self] = &[
        Self::Playback,
        Self::Queue,
        Self::History,
        Self::Bot,
        Self::Discord,
        Self::Video,
        Self::Voice,
        Self::Diagnostics,
        Self::Settings,
        Self::System,
    ];

    pub fn from_event_type(event_type: &str) -> Self {
        if event_type.starts_with("system.") {
            Self::System
        } else if event_type.starts_with("voice_triggers.")
            || event_type.starts_with("voice_engine.")
        {
            Self::Voice
        } else if event_type.starts_with("diagnostics.") {
            Self::Diagnostics
        } else if event_type.starts_with("video:") {
            Self::Video
        } else if event_type.starts_with("discord.") {
            Self::Discord
        } else if event_type.starts_with("queue.") || event_type == "playback.queue.updated" {
            Self::Queue
        } else if event_type.starts_with("history.") {
            Self::History
        } else if event_type.starts_with("settings.") {
            Self::Settings
        } else if event_type.starts_with("bot.")
            || event_type.starts_with("auto_channel.")
            || event_type.starts_with("teamspeak.")
            || event_type.starts_with("sound.")
            || event_type.starts_with("command.")
        {
            Self::Bot
        } else {
            Self::Playback
        }
    }

    pub fn is_authorized_for_role(self, role: &str) -> bool {
        match self {
            Self::Voice => role == "admin",
            _ => true,
        }
    }

    pub fn default_topics_for_role(role: &str) -> HashSet<Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(|topic| topic.is_authorized_for_role(role))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WsEnvelope {
    pub v: u8,
    pub seq: u64,
    pub epoch: String,
    pub topic: WsTopic,
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: serde_json::Value,
    pub at: String,
}

impl WsEnvelope {
    pub fn new(event_type: impl Into<String>, payload: serde_json::Value) -> Self {
        let event_type = event_type.into();
        let topic = WsTopic::from_event_type(&event_type);
        Self {
            v: WS_PROTOCOL_VERSION,
            seq: 0,
            epoch: String::new(),
            topic,
            event_type,
            payload,
            at: Utc::now().to_rfc3339(),
        }
    }

    pub fn sequenced(
        event_type: impl Into<String>,
        payload: serde_json::Value,
        seq: u64,
        epoch: impl Into<String>,
    ) -> Self {
        let event_type = event_type.into();
        let topic = WsTopic::from_event_type(&event_type);
        Self {
            v: WS_PROTOCOL_VERSION,
            seq,
            epoch: epoch.into(),
            topic,
            event_type,
            payload,
            at: Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum WsClientCommand {
    Subscribe {
        topics: Vec<WsTopic>,
    },
    Unsubscribe {
        topics: Vec<WsTopic>,
    },
    Resync {
        #[serde(rename = "lastSeq")]
        last_seq: u64,
        epoch: Option<String>,
    },
    Ping,
}

#[derive(Debug)]
pub enum ReplayResult {
    Events(Vec<WsEnvelope>),
    SnapshotRequired,
}

#[derive(Clone)]
pub struct WsHub {
    epoch: Arc<String>,
    seq: Arc<AtomicU64>,
    tx: broadcast::Sender<WsEnvelope>,
    replay: Arc<Mutex<VecDeque<WsEnvelope>>>,
}

impl WsHub {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self {
            epoch: Arc::new(Uuid::new_v4().to_string()),
            seq: Arc::new(AtomicU64::new(0)),
            tx,
            replay: Arc::new(Mutex::new(VecDeque::with_capacity(
                WS_REPLAY_BUFFER_CAPACITY,
            ))),
        }
    }

    pub fn sender(&self) -> broadcast::Sender<WsEnvelope> {
        self.tx.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WsEnvelope> {
        self.tx.subscribe()
    }

    pub fn epoch(&self) -> &str {
        self.epoch.as_str()
    }

    pub fn current_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    pub fn publish(&self, event_type: impl Into<String>, payload: serde_json::Value) -> WsEnvelope {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let envelope = WsEnvelope::sequenced(event_type, payload, seq, self.epoch.as_str());
        if let Ok(mut ring) = self.replay.lock() {
            if ring.len() >= WS_REPLAY_BUFFER_CAPACITY {
                ring.pop_front();
            }
            ring.push_back(envelope.clone());
        }
        let _ = self.tx.send(envelope.clone());
        envelope
    }

    pub fn replay_since(&self, last_seq: u64, client_epoch: Option<&str>) -> ReplayResult {
        if client_epoch.is_some_and(|e| e != self.epoch.as_str()) {
            return ReplayResult::SnapshotRequired;
        }
        let current = self.current_seq();
        if last_seq >= current {
            return ReplayResult::Events(Vec::new());
        }
        let Ok(ring) = self.replay.lock() else {
            return ReplayResult::SnapshotRequired;
        };
        let Some(oldest) = ring.front() else {
            return ReplayResult::SnapshotRequired;
        };
        if last_seq + 1 < oldest.seq {
            return ReplayResult::SnapshotRequired;
        }
        let events = ring
            .iter()
            .filter(|e| e.seq > last_seq)
            .cloned()
            .collect::<Vec<_>>();
        ReplayResult::Events(events)
    }
}

fn coalescing_key(event_type: &str) -> Option<&'static str> {
    match event_type {
        "playback.progress" => Some("playback.progress"),
        "video:progress" => Some("video:progress"),
        "video:torrent" => Some("video:torrent"),
        _ => None,
    }
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/ws", get(ws_handler))
}

async fn ws_handler(
    State(state): State<AppState>,
    jar: CookieJar,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    let sid = jar.get("sid").map(Cookie::value);
    let Ok(session) = state.auth.authenticate_cookie(sid) else {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "error": "Não autenticado" })),
        )
            .into_response();
    };
    match ws {
        Ok(upgrade) => upgrade
            .on_upgrade(move |socket| handle_socket(socket, state, session.role))
            .into_response(),
        Err(rejection) => rejection.into_response(),
    }
}

async fn send_envelope(socket: &mut WebSocket, envelope: &WsEnvelope) -> bool {
    let Ok(text) = serde_json::to_string(envelope) else {
        return true;
    };
    socket.send(Message::Text(text.into())).await.is_ok()
}

async fn send_initial_snapshots(
    socket: &mut WebSocket,
    state: &AppState,
    topics: &HashSet<WsTopic>,
) -> bool {
    let epoch = state.ws_hub.epoch();

    if topics.contains(&WsTopic::Bot) {
        let bot_status = state.teamspeak.status();
        if !send_envelope(
            socket,
            &WsEnvelope::sequenced("bot.status", json!(bot_status), 0, epoch),
        )
        .await
        {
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
            &WsEnvelope::sequenced("auto_channel.status", json!(ac_status), 0, epoch),
        )
        .await
        {
            return false;
        }
    }

    if topics.contains(&WsTopic::Video) {
        let video_status = state.video_player.status();
        if let Ok(mut val) = serde_json::to_value(&video_status)
            && let Some(obj) = val.as_object_mut()
        {
            if let Some(s) = obj.get("state").and_then(serde_json::Value::as_str) {
                obj.insert("state".to_owned(), json!(s.to_ascii_lowercase()));
            }
            if !send_envelope(socket, &WsEnvelope::sequenced("video:state", val, 0, epoch)).await {
                return false;
            }
        }
    }

    if topics.contains(&WsTopic::Playback) {
        let mut now_playing_snap = state.now_playing.snapshot();
        now_playing_snap.updated_at = Utc::now().to_rfc3339();
        if !send_envelope(
            socket,
            &WsEnvelope::sequenced("now_playing.snapshot", json!(now_playing_snap), 0, epoch),
        )
        .await
        {
            return false;
        }

        let initial_prefetch = WsEnvelope::sequenced(
            "prefetch.status",
            state
                .prefetch
                .telemetry()
                .map_or(serde_json::Value::Null, |t| json!(t)),
            0,
            epoch,
        );
        if !send_envelope(socket, &initial_prefetch).await {
            return false;
        }
    }

    true
}

async fn flush_coalesced(
    socket: &mut WebSocket,
    state: &AppState,
    pending: &mut HashMap<&'static str, WsEnvelope>,
) -> bool {
    if pending.is_empty() {
        return true;
    }
    let mut items: Vec<WsEnvelope> = pending.drain().map(|(_, v)| v).collect();
    items.sort_by_key(|e| e.seq);
    for env in items {
        if !send_envelope(socket, &env).await {
            return false;
        }
        state.diagnostics.ws_message_sent();
    }
    true
}

async fn handle_client_command(
    socket: &mut WebSocket,
    state: &AppState,
    role: &str,
    subscribed_topics: &mut HashSet<WsTopic>,
    coalesced: &mut HashMap<&'static str, WsEnvelope>,
    cmd: WsClientCommand,
) -> bool {
    match cmd {
        WsClientCommand::Subscribe { topics } => {
            let mut added = HashSet::new();
            for topic in topics {
                if topic.is_authorized_for_role(role) && subscribed_topics.insert(topic) {
                    added.insert(topic);
                }
            }
            if !added.is_empty() && !send_initial_snapshots(socket, state, &added).await {
                return false;
            }
            let ack = WsEnvelope::sequenced(
                "system.subscribed",
                json!({ "topics": subscribed_topics.iter().copied().collect::<Vec<_>>() }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &ack).await
        }
        WsClientCommand::Unsubscribe { topics } => {
            for topic in topics {
                if topic != WsTopic::System {
                    subscribed_topics.remove(&topic);
                }
            }
            let ack = WsEnvelope::sequenced(
                "system.subscribed",
                json!({ "topics": subscribed_topics.iter().copied().collect::<Vec<_>>() }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &ack).await
        }
        WsClientCommand::Resync { last_seq, epoch } => {
            if !flush_coalesced(socket, state, coalesced).await {
                return false;
            }
            match state.ws_hub.replay_since(last_seq, epoch.as_deref()) {
                ReplayResult::Events(events) => {
                    for env in events {
                        if env.topic == WsTopic::System || subscribed_topics.contains(&env.topic) {
                            if !send_envelope(socket, &env).await {
                                return false;
                            }
                            state.diagnostics.ws_message_sent();
                        }
                    }
                    true
                }
                ReplayResult::SnapshotRequired => {
                    let cur_seq = state.ws_hub.current_seq();
                    if !send_initial_snapshots(socket, state, subscribed_topics).await {
                        return false;
                    }
                    let resync_env = WsEnvelope::sequenced(
                        "system.resync",
                        json!({
                            "reason": "snapshot_required",
                            "seq": cur_seq,
                            "epoch": state.ws_hub.epoch(),
                        }),
                        cur_seq,
                        state.ws_hub.epoch(),
                    );
                    send_envelope(socket, &resync_env).await
                }
            }
        }
        WsClientCommand::Ping => {
            let pong = WsEnvelope::sequenced(
                "system.pong",
                json!({ "seq": state.ws_hub.current_seq() }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &pong).await
        }
    }
}

async fn handle_broadcast_result(
    socket: &mut WebSocket,
    state: &AppState,
    subscribed_topics: &HashSet<WsTopic>,
    coalesced: &mut HashMap<&'static str, WsEnvelope>,
    snapshot_seq: u64,
    event: Result<WsEnvelope, RecvError>,
) -> bool {
    match event {
        Ok(mut envelope) => {
            if envelope.seq > 0 && envelope.seq <= snapshot_seq {
                return true;
            }
            if envelope.epoch.is_empty() {
                envelope.epoch = state.ws_hub.epoch().to_owned();
            }
            if envelope.topic != WsTopic::System && !subscribed_topics.contains(&envelope.topic) {
                return true;
            }
            if let Some(key) = coalescing_key(&envelope.event_type) {
                coalesced.insert(key, envelope);
                return true;
            }
            if !flush_coalesced(socket, state, coalesced).await {
                return false;
            }
            if !send_envelope(socket, &envelope).await {
                return false;
            }
            state.diagnostics.ws_message_sent();
            true
        }
        Err(RecvError::Lagged(skipped)) => {
            state.diagnostics.ws_lagged(skipped);
            tracing::warn!(
                skipped,
                "slow websocket client lagged behind broadcast; resynchronizing"
            );
            coalesced.clear();
            let cur_seq = state.ws_hub.current_seq();
            if !send_initial_snapshots(socket, state, subscribed_topics).await {
                return false;
            }
            let resync_env = WsEnvelope::sequenced(
                "system.resync",
                json!({
                    "reason": "lagged",
                    "skipped": skipped,
                    "seq": cur_seq,
                    "epoch": state.ws_hub.epoch(),
                }),
                cur_seq,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &resync_env).await
        }
        Err(RecvError::Closed) => false,
    }
}

async fn handle_socket(mut socket: WebSocket, state: AppState, role: String) {
    let _ws_client_guard = state.diagnostics.ws_client_connected();

    let mut subscribed_topics = WsTopic::default_topics_for_role(&role);

    // Subscribe BEFORE capturing snapshots to eliminate the bootstrap race window.
    let mut rx = state.ws_hub.subscribe();
    let snapshot_seq = state.ws_hub.current_seq();

    if !send_initial_snapshots(&mut socket, &state, &subscribed_topics).await {
        return;
    }

    let ready_env = WsEnvelope::sequenced(
        "system.ready",
        json!({
            "v": WS_PROTOCOL_VERSION,
            "epoch": state.ws_hub.epoch(),
            "snapshotSeq": snapshot_seq,
            "topics": subscribed_topics.iter().copied().collect::<Vec<_>>(),
        }),
        snapshot_seq,
        state.ws_hub.epoch(),
    );
    if !send_envelope(&mut socket, &ready_env).await {
        return;
    }

    let mut coalesced: HashMap<&'static str, WsEnvelope> = HashMap::new();
    let mut flush_tick = tokio::time::interval(PROGRESS_COALESCE_INTERVAL);
    flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = flush_tick.tick() => {
                if !flush_coalesced(&mut socket, &state, &mut coalesced).await {
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Ping(data))) => {
                        if socket.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(cmd) = serde_json::from_str::<WsClientCommand>(&text)
                            && !handle_client_command(
                                &mut socket,
                                &state,
                                &role,
                                &mut subscribed_topics,
                                &mut coalesced,
                                cmd,
                            ).await
                        {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
            event = rx.recv() => {
                if !handle_broadcast_result(
                    &mut socket,
                    &state,
                    &subscribed_topics,
                    &mut coalesced,
                    snapshot_seq,
                    event,
                ).await {
                    break;
                }
            }
        }
    }
}
