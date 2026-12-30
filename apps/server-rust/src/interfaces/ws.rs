use std::collections::{HashMap, HashSet, VecDeque};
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
const WS_TOPIC_REPLAY_CAPACITY: usize = 128;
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
        #[serde(default)]
        topic: Option<WsTopic>,
        #[serde(rename = "lastSeq", default)]
        last_seq: u64,
        #[serde(rename = "topicSeqs", default)]
        topic_seqs: Option<HashMap<WsTopic, u64>>,
        epoch: Option<String>,
    },
    Ping,
}

#[derive(Debug)]
pub enum ReplayResult {
    Events(Vec<WsEnvelope>),
    SnapshotRequired,
}

#[derive(Debug, Default)]
struct TopicStream {
    seq: u64,
    replay: VecDeque<WsEnvelope>,
}

#[derive(Clone)]
pub struct WsHub {
    epoch: Arc<String>,
    tx: broadcast::Sender<WsEnvelope>,
    topics: Arc<Mutex<HashMap<WsTopic, TopicStream>>>,
}

impl WsHub {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self {
            epoch: Arc::new(Uuid::new_v4().to_string()),
            tx,
            topics: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Broadcast sender exposed for test subscriptions; all publishers MUST call `publish`.
    pub fn sender(&self) -> broadcast::Sender<WsEnvelope> {
        self.tx.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<WsEnvelope> {
        self.tx.subscribe()
    }

    pub fn receiver_count(&self) -> usize {
        self.tx.receiver_count()
    }

    pub fn epoch(&self) -> &str {
        self.epoch.as_str()
    }

    pub fn topic_seq(&self, topic: WsTopic) -> u64 {
        self.topics
            .lock()
            .ok()
            .and_then(|map| map.get(&topic).map(|stream| stream.seq))
            .unwrap_or(0)
    }

    pub fn topic_seqs_for(&self, topics: &HashSet<WsTopic>) -> HashMap<WsTopic, u64> {
        let guard = self
            .topics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        topics
            .iter()
            .copied()
            .map(|topic| (topic, guard.get(&topic).map_or(0, |stream| stream.seq)))
            .collect()
    }

    /// Publishes an event through the central hub.
    /// High-frequency ephemeral progress ticks (`playback.progress`, `video:progress`,
    /// `video:torrent`) are emitted unsequenced (`seq = 0`) so coalescing never creates gaps.
    /// All state-changing events receive strictly contiguous per-topic sequence numbers
    /// and are retained in the bounded per-topic replay ring buffer.
    pub fn publish(&self, event_type: impl Into<String>, payload: serde_json::Value) -> WsEnvelope {
        let event_type = event_type.into();
        let topic = WsTopic::from_event_type(&event_type);
        if coalescing_key(&event_type).is_some() {
            let envelope = WsEnvelope::sequenced(event_type, payload, 0, self.epoch.as_str());
            let _ = self.tx.send(envelope.clone());
            return envelope;
        }

        let mut guard = self
            .topics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stream = guard.entry(topic).or_default();
        stream.seq = stream.seq.saturating_add(1);
        let env = WsEnvelope::sequenced(event_type, payload, stream.seq, self.epoch.as_str());
        if stream.replay.len() >= WS_TOPIC_REPLAY_CAPACITY {
            stream.replay.pop_front();
        }
        stream.replay.push_back(env.clone());
        // Publish to the non-blocking broadcast channel while still holding the lock
        // so sequence assignment, replay buffer order, and broadcast delivery order match 1:1.
        let _ = self.tx.send(env.clone());
        drop(guard);
        env
    }

    pub fn replay_topic_since(
        &self,
        topic: WsTopic,
        last_seq: u64,
        client_epoch: Option<&str>,
    ) -> ReplayResult {
        if client_epoch.is_some_and(|e| e != self.epoch.as_str()) {
            return ReplayResult::SnapshotRequired;
        }
        let guard = self
            .topics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(stream) = guard.get(&topic) else {
            return ReplayResult::Events(Vec::new());
        };
        if last_seq >= stream.seq {
            return ReplayResult::Events(Vec::new());
        }
        let Some(oldest) = stream.replay.front() else {
            return ReplayResult::SnapshotRequired;
        };
        if last_seq.saturating_add(1) < oldest.seq {
            return ReplayResult::SnapshotRequired;
        }
        let events = stream
            .replay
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
    let items: Vec<WsEnvelope> = pending.drain().map(|(_, v)| v).collect();
    for env in items {
        if !send_envelope(socket, &env).await {
            return false;
        }
        state.diagnostics.ws_message_sent();
    }
    true
}

async fn handle_resync_topic(
    socket: &mut WebSocket,
    state: &AppState,
    topic: WsTopic,
    last_seq: u64,
    epoch: Option<&str>,
    snapshot_seqs: &mut HashMap<WsTopic, u64>,
) -> bool {
    match state.ws_hub.replay_topic_since(topic, last_seq, epoch) {
        ReplayResult::Events(events) => {
            let mut max_seq = last_seq;
            for env in events {
                max_seq = max_seq.max(env.seq);
                if !send_envelope(socket, &env).await {
                    return false;
                }
                state.diagnostics.ws_message_sent();
            }
            let done = WsEnvelope::sequenced(
                "system.resync_complete",
                json!({
                    "topic": topic,
                    "seq": max_seq,
                    "epoch": state.ws_hub.epoch(),
                    "snapshotApplied": false,
                }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &done).await
        }
        ReplayResult::SnapshotRequired => {
            let cur_seq = state.ws_hub.topic_seq(topic);
            snapshot_seqs.insert(topic, cur_seq);
            let single: HashSet<WsTopic> = HashSet::from([topic]);
            if !send_initial_snapshots(socket, state, &single).await {
                return false;
            }
            let done = WsEnvelope::sequenced(
                "system.resync_complete",
                json!({
                    "topic": topic,
                    "seq": cur_seq,
                    "epoch": state.ws_hub.epoch(),
                    "snapshotApplied": true,
                }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &done).await
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_resync_command(
    socket: &mut WebSocket,
    state: &AppState,
    subscribed_topics: &HashSet<WsTopic>,
    snapshot_seqs: &mut HashMap<WsTopic, u64>,
    coalesced: &mut HashMap<&'static str, WsEnvelope>,
    topic: Option<WsTopic>,
    last_seq: u64,
    topic_seqs: Option<HashMap<WsTopic, u64>>,
    epoch: Option<String>,
) -> bool {
    if !flush_coalesced(socket, state, coalesced).await {
        return false;
    }
    if let Some(single_topic) = topic {
        if single_topic == WsTopic::System || !subscribed_topics.contains(&single_topic) {
            return true;
        }
        return handle_resync_topic(
            socket,
            state,
            single_topic,
            last_seq,
            epoch.as_deref(),
            snapshot_seqs,
        )
        .await;
    }
    if let Some(seqs_map) = topic_seqs {
        for (t, s) in seqs_map {
            if t != WsTopic::System
                && subscribed_topics.contains(&t)
                && !handle_resync_topic(socket, state, t, s, epoch.as_deref(), snapshot_seqs).await
            {
                return false;
            }
        }
        return true;
    }
    let fresh_seqs = state.ws_hub.topic_seqs_for(subscribed_topics);
    snapshot_seqs.clone_from(&fresh_seqs);
    if !send_initial_snapshots(socket, state, subscribed_topics).await {
        return false;
    }
    let resync_env = WsEnvelope::sequenced(
        "system.resync",
        json!({
            "reason": "snapshot_required",
            "topicSeqs": fresh_seqs,
            "epoch": state.ws_hub.epoch(),
        }),
        0,
        state.ws_hub.epoch(),
    );
    send_envelope(socket, &resync_env).await
}

async fn handle_client_command(
    socket: &mut WebSocket,
    state: &AppState,
    role: &str,
    subscribed_topics: &mut HashSet<WsTopic>,
    snapshot_seqs: &mut HashMap<WsTopic, u64>,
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
            // Capture sequence floors BEFORE sending snapshots and report ONLY newly added
            // topics so already-subscribed topics and events published mid-snapshot are never skipped.
            let added_seqs = state.ws_hub.topic_seqs_for(&added);
            snapshot_seqs.extend(added_seqs.iter().map(|(&t, &s)| (t, s)));
            if !added.is_empty() && !send_initial_snapshots(socket, state, &added).await {
                return false;
            }
            let ack = WsEnvelope::sequenced(
                "system.subscribed",
                json!({
                    "topics": subscribed_topics.iter().copied().collect::<Vec<_>>(),
                    "topicSeqs": added_seqs,
                }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &ack).await
        }
        WsClientCommand::Unsubscribe { topics } => {
            let mut removed = Vec::new();
            for topic in topics {
                if topic != WsTopic::System && subscribed_topics.remove(&topic) {
                    snapshot_seqs.remove(&topic);
                    removed.push(topic);
                }
            }
            let ack = WsEnvelope::sequenced(
                "system.subscribed",
                json!({
                    "topics": subscribed_topics.iter().copied().collect::<Vec<_>>(),
                    "removedTopics": removed,
                }),
                0,
                state.ws_hub.epoch(),
            );
            send_envelope(socket, &ack).await
        }
        WsClientCommand::Resync {
            topic,
            last_seq,
            topic_seqs,
            epoch,
        } => {
            handle_resync_command(
                socket,
                state,
                subscribed_topics,
                snapshot_seqs,
                coalesced,
                topic,
                last_seq,
                topic_seqs,
                epoch,
            )
            .await
        }
        WsClientCommand::Ping => {
            let pong = WsEnvelope::sequenced(
                "system.pong",
                json!({ "epoch": state.ws_hub.epoch() }),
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
    snapshot_seqs: &mut HashMap<WsTopic, u64>,
    coalesced: &mut HashMap<&'static str, WsEnvelope>,
    event: Result<WsEnvelope, RecvError>,
) -> bool {
    match event {
        Ok(envelope) => {
            if envelope.topic != WsTopic::System && !subscribed_topics.contains(&envelope.topic) {
                return true;
            }
            if envelope.seq > 0 {
                let floor = snapshot_seqs.get(&envelope.topic).copied().unwrap_or(0);
                if envelope.seq <= floor {
                    return true;
                }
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
            let fresh_seqs = state.ws_hub.topic_seqs_for(subscribed_topics);
            snapshot_seqs.clone_from(&fresh_seqs);
            if !send_initial_snapshots(socket, state, subscribed_topics).await {
                return false;
            }
            let resync_env = WsEnvelope::sequenced(
                "system.resync",
                json!({
                    "reason": "lagged",
                    "skipped": skipped,
                    "topicSeqs": fresh_seqs,
                    "epoch": state.ws_hub.epoch(),
                }),
                0,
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

    // Subscribe BEFORE capturing per-topic sequence floors and snapshots to eliminate bootstrap races.
    let mut rx = state.ws_hub.subscribe();
    let mut snapshot_seqs = state.ws_hub.topic_seqs_for(&subscribed_topics);

    if !send_initial_snapshots(&mut socket, &state, &subscribed_topics).await {
        return;
    }

    let ready_env = WsEnvelope::sequenced(
        "system.ready",
        json!({
            "v": WS_PROTOCOL_VERSION,
            "epoch": state.ws_hub.epoch(),
            "topicSeqs": snapshot_seqs,
            "topics": subscribed_topics.iter().copied().collect::<Vec<_>>(),
        }),
        0,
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
                                &mut snapshot_seqs,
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
                    &mut snapshot_seqs,
                    &mut coalesced,
                    event,
                ).await {
                    break;
                }
            }
        }
    }
}
