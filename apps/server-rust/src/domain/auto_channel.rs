use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use tokio::sync::Notify;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::config::settings::{AutoChannelSettings, SelectionStrategy};
use crate::infrastructure::teamspeak::client::TsChannel;
use crate::infrastructure::teamspeak::query::{QueryConfig, fetch_server_query_snapshot};

/// Number of consecutive confirmed empty snapshots required before transitioning to
/// `WaitingIdleTimeout` / exposing `disconnectAt` to the UI. Prevents transient
/// `ServerQuery` hiccups from intermittently showing the bot as leaving.
const EMPTY_POLL_CONFIRMATION_THRESHOLD: u8 = 2;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AutoChannelState {
    Disabled,
    Connected,
    WaitingIdleTimeout,
    MovingChannel,
    Disconnecting,
    WaitingForUsers,
    WaitingJoinDelay,
    Connecting,
    ManuallyDisconnected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryUser {
    pub client_id: u64,
    pub uid: String,
    pub channel_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryChannel {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct QuerySnapshot {
    pub users: Vec<QueryUser>,
    pub channels: Vec<QueryChannel>,
}

/// Exact parity with `AutoChannelManager.status()` in `apps/server/src/auto-channel.ts`.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AutoChannelStatusSnapshot {
    pub enabled: bool,
    pub state: AutoChannelState,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub channel_users: usize,
    pub server_users: usize,
    pub channel_change_at: Option<String>,
    pub disconnect_at: Option<String>,
    pub reconnect_at: Option<String>,
    pub next_target: Option<String>,
    pub last_reason: Option<String>,
}

#[derive(Debug, Clone)]
struct InnerState {
    state: AutoChannelState,
    manual: bool,
    pinned_channel_id: Option<String>,
    retry_seconds: u64,
    generation: u64,
    consecutive_empty_polls: u8,
    snapshot: QuerySnapshot,
    channel_change_at: Option<String>,
    disconnect_at: Option<String>,
    reconnect_at: Option<String>,
    next_target: Option<String>,
    last_reason: Option<String>,
    idle_deadline: Option<Instant>,
    join_deadline: Option<Instant>,
    channel_switch_deadline: Option<Instant>,
    channel_switch_target: Option<(String, String)>,
}

#[derive(Clone)]
pub struct AutoChannelManager {
    inner: Arc<RwLock<InnerState>>,
    wake: Arc<Notify>,
}

impl AutoChannelManager {
    pub fn new(initial: &AutoChannelSettings) -> Self {
        let state = if initial.enabled {
            AutoChannelState::WaitingForUsers
        } else {
            AutoChannelState::Disabled
        };
        Self {
            inner: Arc::new(RwLock::new(InnerState {
                state,
                manual: false,
                pinned_channel_id: None,
                retry_seconds: 0,
                generation: 0,
                consecutive_empty_polls: 0,
                snapshot: QuerySnapshot::default(),
                channel_change_at: None,
                disconnect_at: None,
                reconnect_at: None,
                next_target: None,
                last_reason: None,
                idle_deadline: None,
                join_deadline: None,
                channel_switch_deadline: None,
                channel_switch_target: None,
            })),
            wake: Arc::new(Notify::new()),
        }
    }

    pub fn manual_connect(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.manual = false;
        guard.retry_seconds = 0;
        clear_timers(&mut guard);
        guard.state = AutoChannelState::Connected;
        guard.last_reason = Some("Conexão manual".to_owned());
        drop(guard);
        self.wake.notify_one();
    }

    /// Pins the bot to a channel manually chosen from the frontend.
    /// Priority rule: while at least 1 user remains in this channel, the bot stays here
    /// even if another channel has more users.
    pub fn manual_join_channel(&self, channel_id: &str) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.pinned_channel_id = Some(channel_id.to_owned());
        guard.manual = false;
        guard.retry_seconds = 0;
        clear_timers(&mut guard);
        guard.state = AutoChannelState::Connected;
        guard.last_reason = Some("Canal fixado manualmente pelo painel".to_owned());
        drop(guard);
        self.wake.notify_one();
    }

    pub fn manual_disconnect(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.manual = true;
        guard.pinned_channel_id = None;
        clear_timers(&mut guard);
        guard.state = AutoChannelState::ManuallyDisconnected;
        guard.last_reason = Some("Desconexão manual".to_owned());
        drop(guard);
        self.wake.notify_one();
    }

    pub fn apply_settings(&self, cfg: &AutoChannelSettings, bot_connected: bool) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_timers(&mut guard);
        guard.retry_seconds = 0;
        guard.pinned_channel_id = None;
        if cfg.enabled {
            guard.manual = false;
            guard.state = if bot_connected {
                AutoChannelState::Connected
            } else {
                AutoChannelState::WaitingForUsers
            };
        } else {
            guard.state = AutoChannelState::Disabled;
        }
        drop(guard);
        self.wake.notify_one();
    }

    pub fn status(
        &self,
        cfg: &AutoChannelSettings,
        bot_connected: bool,
        bot_channel_id: Option<String>,
        own_uid: Option<&str>,
    ) -> AutoChannelStatusSnapshot {
        self.status_with_client_id(cfg, bot_connected, bot_channel_id, own_uid, 0)
    }

    pub fn status_with_client_id(
        &self,
        cfg: &AutoChannelSettings,
        bot_connected: bool,
        bot_channel_id: Option<String>,
        own_uid: Option<&str>,
        bot_client_id: u16,
    ) -> AutoChannelStatusSnapshot {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        build_status(
            &guard,
            cfg,
            bot_connected,
            bot_channel_id,
            own_uid,
            bot_client_id,
        )
    }

    /// Spawns the background polling & timer loop matching `AutoChannelManager.start()`.
    pub fn spawn_loop(state: AppState) {
        tokio::spawn(async move {
            let mut last_poll = Instant::now()
                .checked_sub(Duration::from_secs(3600))
                .unwrap_or_else(Instant::now);

            loop {
                let cfg = state.settings.auto_channel();
                let poll_interval =
                    Duration::from_secs(u64::from(cfg.poll_interval_seconds.max(1)));

                if last_poll.elapsed() >= poll_interval {
                    run_tick(&state).await;
                    last_poll = Instant::now();
                }

                check_deadlines(&state).await;

                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                    () = state.auto_channel.wake.notified() => {
                        last_poll = Instant::now()
                            .checked_sub(Duration::from_secs(3600))
                            .unwrap_or_else(Instant::now);
                    }
                }
            }
        });
    }
}

fn clear_timers(guard: &mut InnerState) {
    guard.generation = guard.generation.wrapping_add(1);
    guard.consecutive_empty_polls = 0;
    guard.idle_deadline = None;
    guard.join_deadline = None;
    guard.channel_switch_deadline = None;
    guard.channel_switch_target = None;
    guard.channel_change_at = None;
    guard.disconnect_at = None;
    guard.reconnect_at = None;
    guard.next_target = None;
}

fn is_excluded_user(
    user: &QueryUser,
    cfg: &AutoChannelSettings,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> bool {
    if bot_client_id != 0 && user.client_id == u64::from(bot_client_id) {
        return true;
    }
    if let Some(uid) = own_uid
        && !uid.is_empty()
        && user.uid == uid
    {
        return true;
    }
    cfg.ignored_uids.iter().any(|ig| ig == &user.uid)
}

fn resolve_bot_channel_id(
    snapshot: &QuerySnapshot,
    bot_channel_id: Option<String>,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> String {
    bot_channel_id
        .filter(|cid| !cid.is_empty() && cid != "0")
        .or_else(|| {
            if bot_client_id != 0 {
                snapshot
                    .users
                    .iter()
                    .find(|u| u.client_id == u64::from(bot_client_id))
                    .map(|u| u.channel_id.clone())
            } else {
                None
            }
        })
        .or_else(|| {
            own_uid.and_then(|uid| {
                snapshot
                    .users
                    .iter()
                    .find(|u| !uid.is_empty() && u.uid == uid)
                    .map(|u| u.channel_id.clone())
            })
        })
        .unwrap_or_else(|| "0".to_owned())
}

fn build_status(
    guard: &InnerState,
    cfg: &AutoChannelSettings,
    bot_connected: bool,
    bot_channel_id: Option<String>,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> AutoChannelStatusSnapshot {
    let channel_id = if bot_connected {
        let resolved =
            resolve_bot_channel_id(&guard.snapshot, bot_channel_id, own_uid, bot_client_id);
        if resolved == "0" {
            None
        } else {
            Some(resolved)
        }
    } else {
        None
    };
    let channel_name = channel_id.as_deref().and_then(|cid| {
        guard
            .snapshot
            .channels
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.name.clone())
    });
    let channel_users = channel_id.as_deref().map_or(0, |cid| {
        count_in_channel(&guard.snapshot, cfg, cid, own_uid, bot_client_id)
    });
    let server_users = count_server_users(&guard.snapshot, cfg, own_uid, bot_client_id);

    AutoChannelStatusSnapshot {
        enabled: cfg.enabled,
        state: guard.state,
        channel_id,
        channel_name,
        channel_users,
        server_users,
        channel_change_at: guard.channel_change_at.clone(),
        disconnect_at: guard.disconnect_at.clone(),
        reconnect_at: guard.reconnect_at.clone(),
        next_target: guard.next_target.clone(),
        last_reason: guard.last_reason.clone(),
    }
}

fn count_server_users(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> usize {
    snapshot
        .users
        .iter()
        .filter(|u| !is_excluded_user(u, cfg, own_uid, bot_client_id))
        .count()
}

/// Decision for a connected bot evaluated on each Auto-Channel tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectedDecision {
    /// Stay in the current channel (either pinned manually or still optimal).
    StayConnected,
    /// Move immediately to a target channel (either current is empty or another is strictly busier).
    MoveToMorePopulated { id: String, name: String },
    /// Current channel is empty, but other channels have users: schedule channel switch (NEVER disconnect).
    ScheduleChannelSwitch { next_target: String },
    /// Entire server is empty (0 users in all channels): schedule disconnect after idle timeout.
    ScheduleServerEmptyDisconnect,
}

/// Evaluates the Auto-Channel priority rules for a connected bot:
/// 1. Priority: if the channel was manually pinned from the frontend and still has users, stay here.
/// 2. If the current channel has users (not pinned): stay unless `MostUsers` sees a strictly busier channel.
/// 3. If the current channel is empty and another channel has users: move immediately to the top occupied channel.
/// 4. Only when `server_users == 0` (nobody in any channel): schedule the disconnect timer.
pub fn evaluate_connected_policy(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    current_channel_id: &str,
    own_uid: Option<&str>,
    pinned_channel_id: Option<&str>,
) -> ConnectedDecision {
    evaluate_connected_policy_with_client_id(
        snapshot,
        cfg,
        current_channel_id,
        own_uid,
        0,
        pinned_channel_id,
    )
}

fn is_channel_ignored(ch: &QueryChannel, ignored_channels: &[String]) -> bool {
    let ch_id = ch.id.trim();
    let ch_name_lower = ch.name.trim().to_lowercase();
    ignored_channels.iter().any(|raw| {
        let ig = raw.trim();
        !ig.is_empty() && (ig == ch_id || ig.to_lowercase() == ch_name_lower)
    })
}

fn is_channel_id_ignored(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    channel_id: &str,
) -> bool {
    let cid = channel_id.trim();
    if cfg.ignored_channels.iter().any(|ig| ig.trim() == cid) {
        return true;
    }
    snapshot
        .channels
        .iter()
        .find(|ch| ch.id == cid)
        .is_some_and(|ch| is_channel_ignored(ch, &cfg.ignored_channels))
}

pub fn evaluate_connected_policy_with_client_id(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    current_channel_id: &str,
    own_uid: Option<&str>,
    bot_client_id: u16,
    pinned_channel_id: Option<&str>,
) -> ConnectedDecision {
    let count_here = count_in_channel(snapshot, cfg, current_channel_id, own_uid, bot_client_id);
    let server_users = count_server_users(snapshot, cfg, own_uid, bot_client_id);
    let targets = ranked_targets_with_client_id(snapshot, cfg, own_uid, bot_client_id);
    let current_ignored = is_channel_id_ignored(snapshot, cfg, current_channel_id);

    if count_here > 0 {
        if pinned_channel_id == Some(current_channel_id) {
            return ConnectedDecision::StayConnected;
        }
        if !current_ignored {
            if cfg.selection_strategy == SelectionStrategy::MostUsers
                && let Some((best_ch, best_count)) =
                    targets.iter().find(|(ch, _)| ch.id != current_channel_id)
                && *best_count > count_here
            {
                return ConnectedDecision::MoveToMorePopulated {
                    id: best_ch.id.clone(),
                    name: best_ch.name.clone(),
                };
            }
            return ConnectedDecision::StayConnected;
        }
    }

    if let Some((next_ch, _)) = targets.iter().find(|(ch, _)| ch.id != current_channel_id) {
        return ConnectedDecision::MoveToMorePopulated {
            id: next_ch.id.clone(),
            name: next_ch.name.clone(),
        };
    }

    // No eligible (non-ignored) channel has users anywhere on the server
    // (either server_users == 0 or all remaining users are in ignored channels such as AFK).
    if server_users == 0 || targets.is_empty() {
        return ConnectedDecision::ScheduleServerEmptyDisconnect;
    }

    ConnectedDecision::StayConnected
}

fn count_in_channel(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    channel_id: &str,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> usize {
    snapshot
        .users
        .iter()
        .filter(|u| u.channel_id == channel_id && !is_excluded_user(u, cfg, own_uid, bot_client_id))
        .count()
}

pub fn ranked_targets(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    own_uid: Option<&str>,
) -> Vec<(QueryChannel, usize)> {
    ranked_targets_with_client_id(snapshot, cfg, own_uid, 0)
}

pub fn ranked_targets_with_client_id(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> Vec<(QueryChannel, usize)> {
    let mut list: Vec<(QueryChannel, usize)> = snapshot
        .channels
        .iter()
        .filter(|ch| !is_channel_ignored(ch, &cfg.ignored_channels))
        .map(|ch| {
            (
                ch.clone(),
                count_in_channel(snapshot, cfg, &ch.id, own_uid, bot_client_id),
            )
        })
        .filter(|(_, count)| *count > 0)
        .collect();

    match cfg.selection_strategy {
        SelectionStrategy::MostUsers => {
            list.sort_by(|(ca, na), (cb, nb)| {
                nb.cmp(na).then_with(|| numeric_id_cmp(&ca.id, &cb.id))
            });
        }
        SelectionStrategy::FirstAvailable => {
            list.sort_by(|(ca, _), (cb, _)| numeric_id_cmp(&ca.id, &cb.id));
        }
    }
    list
}

fn numeric_id_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        _ => a.cmp(b),
    }
}

/// Pure channel selection helper returning the top target channel.
pub fn select_target_channel(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    bot_uid: Option<&str>,
) -> Option<(QueryChannel, usize)> {
    ranked_targets(snapshot, cfg, bot_uid).into_iter().next()
}

/// Resolves the "home" channel for `/api/bot/leave` and `!leave`:
/// 1. If `configured_channel` is non-empty, match by exact channel ID or case-insensitive name.
/// 2. Otherwise (or if not found), fall back to the first non-ignored root channel (`parent_id == "0"`),
///    then the first non-ignored channel, and finally the first available channel.
#[must_use]
pub fn resolve_home_channel(
    channels: &[TsChannel],
    configured_channel: &str,
    ignored_channels: &[String],
) -> Option<TsChannel> {
    let trimmed = configured_channel.trim();
    if !trimmed.is_empty() {
        let lower = trimmed.to_lowercase();
        if let Some(found) = channels
            .iter()
            .find(|ch| ch.id == trimmed || ch.name.trim().to_lowercase() == lower)
        {
            return Some(found.clone());
        }
    }

    let is_ignored = |ch: &TsChannel| {
        let qch = QueryChannel {
            id: ch.id.clone(),
            name: ch.name.clone(),
        };
        is_channel_ignored(&qch, ignored_channels)
    };

    let mut non_ignored_roots: Vec<&TsChannel> = channels
        .iter()
        .filter(|ch| ch.parent_id == "0" && !is_ignored(ch))
        .collect();
    non_ignored_roots.sort_by(|a, b| numeric_id_cmp(&a.id, &b.id));
    if let Some(ch) = non_ignored_roots.first() {
        return Some((*ch).clone());
    }

    let mut non_ignored: Vec<&TsChannel> = channels.iter().filter(|ch| !is_ignored(ch)).collect();
    non_ignored.sort_by(|a, b| numeric_id_cmp(&a.id, &b.id));
    if let Some(ch) = non_ignored.first() {
        return Some((*ch).clone());
    }

    channels.first().cloned()
}

/// Reconciles a `ServerQuery` snapshot with the live UDP directory when the bot is connected.
/// Prevents a transient/incomplete `ServerQuery` response (0 channels or 0 users while UDP still
/// sees real users) from falsely triggering an idle disconnect.
#[must_use]
pub fn reconcile_connected_snapshot(
    query_snapshot: QuerySnapshot,
    udp_channels: Vec<QueryChannel>,
    udp_users: Vec<QueryUser>,
    cfg: &AutoChannelSettings,
    own_uid: Option<&str>,
    bot_client_id: u16,
) -> QuerySnapshot {
    if udp_channels.is_empty() {
        return query_snapshot;
    }
    let udp_snapshot = QuerySnapshot {
        users: udp_users,
        channels: udp_channels,
    };
    if query_snapshot.channels.is_empty() {
        return udp_snapshot;
    }
    let query_users = count_server_users(&query_snapshot, cfg, own_uid, bot_client_id);
    let udp_user_count = count_server_users(&udp_snapshot, cfg, own_uid, bot_client_id);
    if query_users == 0 && udp_user_count > 0 {
        tracing::warn!(
            udp_users = udp_user_count,
            "auto-channel: ServerQuery returned 0 users while live UDP directory reports active users; using UDP snapshot"
        );
        return udp_snapshot;
    }
    query_snapshot
}

fn live_udp_snapshot(state: &AppState) -> (Vec<QueryChannel>, Vec<QueryUser>) {
    let channels = state
        .teamspeak
        .channels()
        .into_iter()
        .map(|c| QueryChannel {
            id: c.id,
            name: c.name,
        })
        .collect();
    let users = state
        .teamspeak
        .users()
        .into_iter()
        .map(|u| QueryUser {
            client_id: u.id,
            uid: u.uid,
            channel_id: u.channel_id,
        })
        .collect();
    (channels, users)
}

async fn fetch_snapshot(state: &AppState) -> Result<QuerySnapshot, String> {
    let connected = state.teamspeak.status().connected;
    let cfg = state.settings.auto_channel();
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();

    match QueryConfig::from_env(&state.env) {
        Ok(qcfg) => match fetch_server_query_snapshot(&qcfg).await {
            Ok(snap) => {
                if connected {
                    let (udp_channels, udp_users) = live_udp_snapshot(state);
                    Ok(reconcile_connected_snapshot(
                        snap,
                        udp_channels,
                        udp_users,
                        &cfg,
                        own_uid.as_deref(),
                        bot_client_id,
                    ))
                } else {
                    Ok(snap)
                }
            }
            Err(err) => {
                if connected {
                    let (udp_channels, udp_users) = live_udp_snapshot(state);
                    if !udp_channels.is_empty() {
                        tracing::warn!(
                            error = %err,
                            "auto-channel: ServerQuery poll failed while connected; falling back to live UDP directory"
                        );
                        return Ok(QuerySnapshot {
                            users: udp_users,
                            channels: udp_channels,
                        });
                    }
                }
                Err(err.to_string())
            }
        },
        Err(err) => {
            // If ServerQuery is not configured, fall back to live UDP directory when connected.
            if connected {
                let (channels, users) = live_udp_snapshot(state);
                if channels.is_empty() {
                    return Err("Diretório UDP ainda sem canais carregados".to_owned());
                }
                Ok(QuerySnapshot { users, channels })
            } else {
                Err(err.to_string())
            }
        }
    }
}

fn emit_auto_event(
    state: &AppState,
    event_type: &str,
    reason: &str,
    from: Option<&str>,
    to: Option<&str>,
) {
    let cfg = state.settings.auto_channel();
    let bot = state.teamspeak.status();
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let status = {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.last_reason = Some(reason.to_owned());
        build_status(
            &guard,
            &cfg,
            bot.connected,
            bot.channel_id,
            own_uid.as_deref(),
            bot_client_id,
        )
    };
    state.broadcast(
        event_type,
        json!({
            "reason": reason,
            "from": from,
            "to": to,
            "users": status.server_users,
        }),
    );
    if let Ok(val) = serde_json::to_value(&status) {
        state.broadcast("auto_channel.status", val);
    }
}

fn broadcast_status_only(state: &AppState) {
    let cfg = state.settings.auto_channel();
    let bot = state.teamspeak.status();
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let status = state.auto_channel.status_with_client_id(
        &cfg,
        bot.connected,
        bot.channel_id,
        own_uid.as_deref(),
        bot_client_id,
    );
    if let Ok(val) = serde_json::to_value(&status) {
        state.broadcast("auto_channel.status", val);
    }
}

#[allow(clippy::too_many_lines)]
async fn run_tick(state: &AppState) {
    let cfg = state.settings.auto_channel();
    let (manual, generation) = {
        let guard = state
            .auto_channel
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.manual, guard.generation)
    };
    if !cfg.enabled || manual {
        return;
    }

    let snapshot = match fetch_snapshot(state).await {
        Ok(s) => s,
        Err(err) => {
            tracing::warn!(error = %err, "auto-channel ServerQuery poll failed");
            {
                let mut guard = state
                    .auto_channel
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.generation == generation {
                    guard.state = AutoChannelState::Error;
                }
            }
            emit_auto_event(state, "auto_channel.error", &err, None, None);
            return;
        }
    };

    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let previous: HashMap<String, String> = {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation != generation || guard.manual {
            return;
        }
        let prev = guard
            .snapshot
            .users
            .iter()
            .map(|u| (u.uid.clone(), u.channel_id.clone()))
            .collect();
        guard.snapshot = snapshot.clone();
        prev
    };

    emit_presence_changes(
        state,
        &cfg,
        &previous,
        &snapshot,
        own_uid.as_deref(),
        bot_client_id,
    );

    let bot = state.teamspeak.status();
    if bot.connected {
        let current =
            resolve_bot_channel_id(&snapshot, bot.channel_id, own_uid.as_deref(), bot_client_id);

        let pinned_channel = {
            state
                .auto_channel
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pinned_channel_id
                .clone()
        };

        let decision = evaluate_connected_policy_with_client_id(
            &snapshot,
            &cfg,
            &current,
            own_uid.as_deref(),
            bot_client_id,
            pinned_channel.as_deref(),
        );

        let emit_kind = {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            apply_connected_decision(&mut guard, decision, &cfg, &current, Instant::now())
        };

        if let Some((ev, reason)) = emit_kind {
            emit_auto_event(state, ev, reason, Some(&current), None);
        } else {
            broadcast_status_only(state);
        }
    } else {
        let targets =
            ranked_targets_with_client_id(&snapshot, &cfg, own_uid.as_deref(), bot_client_id);
        let mut emit_kind: Option<(&str, &str)> = None;
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.join_deadline.is_some() && targets.is_empty() {
                guard.join_deadline = None;
                guard.reconnect_at = None;
                guard.next_target = None;
                guard.state = AutoChannelState::WaitingForUsers;
                emit_kind = Some((
                    "auto_channel.join_cancelled",
                    "Usuários saíram durante a espera",
                ));
            } else if guard.join_deadline.is_none() && !targets.is_empty() {
                guard.state = AutoChannelState::WaitingJoinDelay;
                let wait_secs = u64::from(cfg.join_delay_seconds).max(guard.retry_seconds);
                guard.join_deadline = Some(Instant::now() + Duration::from_secs(wait_secs));
                guard.reconnect_at = Some(deadline_iso(wait_secs));
                guard.next_target = Some(targets[0].0.name.clone());
                emit_kind = Some(("auto_channel.join_scheduled", "Usuário detectado"));
            } else if guard.join_deadline.is_none() {
                guard.state = AutoChannelState::WaitingForUsers;
            }
        }
        if let Some((ev, reason)) = emit_kind {
            emit_auto_event(state, ev, reason, None, None);
        } else {
            broadcast_status_only(state);
        }
    }
}

fn emit_presence_changes(
    state: &AppState,
    cfg: &AutoChannelSettings,
    previous: &HashMap<String, String>,
    current: &QuerySnapshot,
    own_uid: Option<&str>,
    bot_client_id: u16,
) {
    for user in &current.users {
        if user.uid.is_empty() || is_excluded_user(user, cfg, own_uid, bot_client_id) {
            continue;
        }
        match previous.get(&user.uid) {
            None => emit_auto_event(
                state,
                "auto_channel.user_detected",
                "Usuário conectado",
                None,
                Some(&user.channel_id),
            ),
            Some(old_cid) if old_cid != &user.channel_id => emit_auto_event(
                state,
                "auto_channel.user_moved",
                "Usuário mudou de canal",
                Some(old_cid),
                Some(&user.channel_id),
            ),
            Some(_) => {}
        }
    }

    for (uid, old_cid) in previous {
        if uid.is_empty()
            || Some(uid.as_str()) == own_uid
            || cfg.ignored_uids.iter().any(|ig| ig == uid)
        {
            continue;
        }
        if !current.users.iter().any(|u| &u.uid == uid) {
            emit_auto_event(
                state,
                "auto_channel.user_left",
                "Usuário desconectado",
                Some(old_cid),
                None,
            );
        }
    }
}

#[allow(clippy::too_many_lines)]
fn apply_connected_decision(
    guard: &mut InnerState,
    decision: ConnectedDecision,
    cfg: &AutoChannelSettings,
    current: &str,
    now: Instant,
) -> Option<(&'static str, &'static str)> {
    guard.join_deadline = None;
    guard.reconnect_at = None;

    match decision {
        ConnectedDecision::StayConnected => {
            guard.consecutive_empty_polls = 0;
            let had_timer = guard.idle_deadline.take().is_some()
                || guard.channel_switch_deadline.take().is_some()
                || guard.disconnect_at.is_some()
                || guard.channel_change_at.is_some();
            guard.channel_switch_target = None;
            guard.channel_change_at = None;
            guard.disconnect_at = None;
            guard.next_target = None;
            guard.state = AutoChannelState::Connected;
            if had_timer {
                tracing::info!(
                    current_channel = %current,
                    "auto-channel: scheduled disconnect/switch cancelled (users present)"
                );
                Some(("auto_channel.idle_cancelled", "Usuários presentes no canal"))
            } else {
                None
            }
        }
        ConnectedDecision::MoveToMorePopulated { id, name } => {
            guard.consecutive_empty_polls = 0;
            if guard.pinned_channel_id.as_deref() == Some(current) {
                guard.pinned_channel_id = None;
            }
            // Never schedule disconnect while another eligible channel has users.
            guard.idle_deadline = None;
            guard.disconnect_at = None;
            guard.state = AutoChannelState::Connected;

            if guard.channel_switch_deadline.is_none() {
                let wait_secs = u64::from(cfg.poll_interval_seconds.max(1));
                guard.channel_switch_deadline = Some(now + Duration::from_secs(wait_secs));
                guard.channel_switch_target = Some((id, name.clone()));
                guard.channel_change_at = Some(deadline_iso(wait_secs));
                guard.next_target = Some(name);
                Some((
                    "auto_channel.channel_switch_scheduled",
                    "Aguardando intervalo de monitoramento para trocar de canal",
                ))
            } else {
                guard.channel_switch_target = Some((id, name.clone()));
                guard.next_target = Some(name);
                None
            }
        }
        ConnectedDecision::ScheduleChannelSwitch { next_target } => {
            guard.consecutive_empty_polls = 0;
            if guard.pinned_channel_id.as_deref() == Some(current) {
                guard.pinned_channel_id = None;
            }
            guard.disconnect_at = None;
            if guard.idle_deadline.is_none() {
                guard.state = AutoChannelState::WaitingIdleTimeout;
                let secs = u64::from(cfg.idle_timeout_seconds);
                guard.idle_deadline = Some(now + Duration::from_secs(secs));
                guard.channel_change_at = Some(deadline_iso(secs));
                guard.next_target = Some(next_target);
                Some((
                    "auto_channel.idle_started",
                    "Canal vazio; aguardando troca para canal ocupado",
                ))
            } else {
                guard.next_target = Some(next_target);
                None
            }
        }
        ConnectedDecision::ScheduleServerEmptyDisconnect => {
            guard.channel_switch_deadline = None;
            guard.channel_switch_target = None;
            guard.next_target = None;
            guard.channel_change_at = None;
            guard.consecutive_empty_polls = guard.consecutive_empty_polls.saturating_add(1);
            if guard.consecutive_empty_polls < EMPTY_POLL_CONFIRMATION_THRESHOLD {
                tracing::debug!(
                    current_channel = %current,
                    consecutive_empty_polls = guard.consecutive_empty_polls,
                    "auto-channel: empty server detected on poll; awaiting confirmation poll before scheduling disconnect"
                );
                guard.state = AutoChannelState::Connected;
                return None;
            }
            if guard.pinned_channel_id.as_deref() == Some(current) {
                guard.pinned_channel_id = None;
            }
            if guard.idle_deadline.is_none() {
                guard.state = AutoChannelState::WaitingIdleTimeout;
                let secs = u64::from(cfg.idle_timeout_seconds);
                guard.idle_deadline = Some(now + Duration::from_secs(secs));
                let iso = deadline_iso(secs);
                if cfg.disconnect_when_empty {
                    guard.disconnect_at = Some(iso.clone());
                }
                tracing::info!(
                    current_channel = %current,
                    idle_timeout_seconds = secs,
                    disconnect_when_empty = cfg.disconnect_when_empty,
                    disconnect_at = %iso,
                    "auto-channel: emitting bot disconnect schedule (no eligible channel with users)"
                );
                Some((
                    "auto_channel.idle_started",
                    "Nenhum canal elegível com usuários",
                ))
            } else if cfg.disconnect_when_empty && guard.disconnect_at.is_none() {
                let secs = u64::from(cfg.idle_timeout_seconds);
                let iso = deadline_iso(secs);
                guard.disconnect_at = Some(iso.clone());
                tracing::info!(
                    current_channel = %current,
                    idle_timeout_seconds = secs,
                    disconnect_at = %iso,
                    "auto-channel: emitting bot disconnect deadline"
                );
                None
            } else {
                None
            }
        }
    }
}

async fn check_deadlines(state: &AppState) {
    let now = Instant::now();
    let (join_due, switch_due, idle_due, generation) = {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let j = guard.join_deadline.is_some_and(|d| now >= d);
        let s = guard.channel_switch_deadline.is_some_and(|d| now >= d);
        let i = guard.idle_deadline.is_some_and(|d| now >= d);
        if j {
            guard.join_deadline = None;
            guard.reconnect_at = None;
        }
        if s {
            guard.channel_switch_deadline = None;
            guard.channel_change_at = None;
        }
        if i {
            guard.idle_deadline = None;
        }
        (j, s, i, guard.generation)
    };

    if join_due {
        handle_join_expired(state, generation).await;
    }
    if switch_due {
        handle_channel_switch_expired(state, generation).await;
    }
    if idle_due {
        handle_idle_expired(state, generation).await;
    }
}

#[allow(clippy::too_many_lines)]
async fn handle_channel_switch_expired(state: &AppState, generation: u64) {
    let cfg = state.settings.auto_channel();
    if !cfg.enabled || !state.teamspeak.status().connected {
        return;
    }
    let snapshot = match fetch_snapshot(state).await {
        Ok(s) => s,
        Err(err) => {
            emit_auto_event(state, "auto_channel.error", &err, None, None);
            return;
        }
    };
    let bot = state.teamspeak.status();
    if !bot.connected {
        return;
    }
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let current =
        resolve_bot_channel_id(&snapshot, bot.channel_id, own_uid.as_deref(), bot_client_id);
    let pinned_channel = {
        let guard = state
            .auto_channel
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation != generation || guard.manual {
            return;
        }
        guard.pinned_channel_id.clone()
    };

    let decision = evaluate_connected_policy_with_client_id(
        &snapshot,
        &cfg,
        &current,
        own_uid.as_deref(),
        bot_client_id,
        pinned_channel.as_deref(),
    );

    let ConnectedDecision::MoveToMorePopulated {
        id: target_id,
        name: target_name,
    } = decision
    else {
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.channel_switch_target = None;
            guard.channel_change_at = None;
            guard.next_target = None;
            guard.state = AutoChannelState::Connected;
        }
        broadcast_status_only(state);
        return;
    };

    {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation != generation || guard.manual {
            return;
        }
        guard.snapshot = snapshot;
        guard.state = AutoChannelState::MovingChannel;
        guard.next_target = Some(target_name.clone());
    }
    broadcast_status_only(state);

    tracing::info!(
        from_channel = %current,
        to_channel = %target_id,
        to_name = %target_name,
        "auto-channel: monitoring interval elapsed; moving bot to target channel"
    );
    match state.teamspeak.join_channel(&target_id).await {
        Ok(status) => {
            if let Ok(val) = serde_json::to_value(&status) {
                state.broadcast("bot.channel.changed", val);
            }
            {
                let mut guard = state
                    .auto_channel
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.state = AutoChannelState::Connected;
                guard.channel_switch_target = None;
                guard.channel_change_at = None;
                guard.next_target = None;
            }
            emit_auto_event(
                state,
                "auto_channel.channel_changed",
                "Bot movido para canal com mais usuários",
                Some(&current),
                Some(&target_id),
            );
        }
        Err(err) => {
            {
                let mut guard = state
                    .auto_channel
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.state = AutoChannelState::Connected;
                guard.channel_switch_target = None;
                guard.channel_change_at = None;
                guard.next_target = None;
            }
            emit_auto_event(
                state,
                "auto_channel.error",
                &err.to_string(),
                Some(&current),
                Some(&target_id),
            );
        }
    }
}

#[allow(clippy::too_many_lines)]
async fn handle_join_expired(state: &AppState, generation: u64) {
    let cfg = state.settings.auto_channel();
    if !cfg.enabled {
        return;
    }
    let snapshot = match fetch_snapshot(state).await {
        Ok(s) => s,
        Err(err) => {
            set_error_with_backoff(state, generation, &err);
            return;
        }
    };
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let targets = ranked_targets_with_client_id(&snapshot, &cfg, own_uid.as_deref(), bot_client_id);
    if targets.is_empty() {
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.state = AutoChannelState::WaitingForUsers;
            guard.next_target = None;
        }
        emit_auto_event(
            state,
            "auto_channel.join_cancelled",
            "Usuários saíram",
            None,
            None,
        );
        return;
    }

    {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation != generation || guard.manual {
            return;
        }
        guard.snapshot = snapshot;
        guard.state = AutoChannelState::Connecting;
    }
    broadcast_status_only(state);

    let conn = state.settings.connection();
    let app_cfg = state.settings.application();
    let host = conn
        .host
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| state.env.ts_host.clone());
    let port = conn.port.unwrap_or(state.env.ts_port);

    // Always connect via the server's default channel ("") during Auto-Channel join so a
    // missing or renamed `app.channel` never blocks joining the elected target channel.
    if let Err(err) = state
        .teamspeak
        .connect(&state.env, &host, port, &app_cfg.bot_name, "")
        .await
    {
        let _ = state.teamspeak.disconnect().await;
        set_error_with_backoff(state, generation, &err.to_string());
        return;
    }

    let mut last_join_err = String::from("Falha ao mover para canal ocupado");
    for (target, _) in targets {
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.generation != generation || guard.manual {
                return;
            }
            guard.next_target = Some(target.name.clone());
        }
        emit_auto_event(
            state,
            "auto_channel.target_selected",
            "Canal ocupado selecionado",
            None,
            Some(&target.id),
        );

        let current_cid = state.teamspeak.status().channel_id;
        let join_res = if current_cid.as_deref() == Some(target.id.as_str()) {
            Ok(state.teamspeak.status())
        } else {
            state.teamspeak.join_channel(&target.id).await
        };

        match join_res {
            Ok(status) => {
                if let Ok(val) = serde_json::to_value(&status) {
                    state.broadcast("bot.connected", val.clone());
                    state.broadcast("bot.channel.changed", val);
                }
                {
                    let mut guard = state
                        .auto_channel
                        .inner
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.retry_seconds = 0;
                    guard.consecutive_empty_polls = 0;
                    guard.next_target = None;
                    guard.state = AutoChannelState::Connected;
                }
                emit_auto_event(
                    state,
                    "auto_channel.reconnected",
                    "Usuários presentes no canal",
                    None,
                    Some(&target.id),
                );
                return;
            }
            Err(err) => {
                last_join_err = err.to_string();
                emit_auto_event(
                    state,
                    "auto_channel.error",
                    &last_join_err,
                    None,
                    Some(&target.id),
                );
            }
        }
    }

    // All target join attempts failed; disconnect and schedule backoff retry instead of
    // leaving the state machine stuck in `Connecting`.
    let _ = state.teamspeak.disconnect().await;
    set_error_with_backoff(state, generation, &last_join_err);
}

#[allow(clippy::too_many_lines)]
async fn handle_idle_expired(state: &AppState, generation: u64) {
    let cfg = state.settings.auto_channel();
    if !cfg.enabled {
        return;
    }
    let snapshot = match fetch_snapshot(state).await {
        Ok(s) => s,
        Err(err) => {
            emit_auto_event(state, "auto_channel.error", &err, None, None);
            return;
        }
    };
    let bot = state.teamspeak.status();
    if !bot.connected {
        return;
    }
    let own_uid = state.teamspeak.own_uid();
    let bot_client_id = state.teamspeak.client_id();
    let from = resolve_bot_channel_id(&snapshot, bot.channel_id, own_uid.as_deref(), bot_client_id);
    if !is_channel_id_ignored(&snapshot, &cfg, &from)
        && count_in_channel(&snapshot, &cfg, &from, own_uid.as_deref(), bot_client_id) > 0
    {
        return;
    }
    emit_auto_event(
        state,
        "auto_channel.idle_expired",
        "Canal vazio pelo tempo configurado",
        Some(&from),
        None,
    );

    let targets = ranked_targets_with_client_id(&snapshot, &cfg, own_uid.as_deref(), bot_client_id);
    for (target, _) in targets.iter().filter(|(c, _)| c.id != from) {
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.generation != generation || guard.manual {
                return;
            }
            guard.state = AutoChannelState::MovingChannel;
            guard.next_target = Some(target.name.clone());
        }
        emit_auto_event(
            state,
            "auto_channel.target_selected",
            "Canal ocupado selecionado",
            Some(&from),
            Some(&target.id),
        );
        if let Ok(status) = state.teamspeak.join_channel(&target.id).await {
            if let Ok(val) = serde_json::to_value(&status) {
                state.broadcast("bot.channel.changed", val);
            }
            {
                let mut guard = state
                    .auto_channel
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.state = AutoChannelState::Connected;
                guard.channel_change_at = None;
                guard.disconnect_at = None;
                guard.next_target = None;
            }
            emit_auto_event(
                state,
                "auto_channel.channel_changed",
                "Bot movido para canal ocupado",
                Some(&from),
                Some(&target.id),
            );
            return;
        }
    }

    if targets.is_empty() && cfg.disconnect_when_empty {
        tracing::info!(
            from_channel = %from,
            "auto-channel: idle timeout expired with no eligible channels; disconnecting bot"
        );
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.state = AutoChannelState::Disconnecting;
        }
        let status = state.teamspeak.disconnect().await;
        if let Ok(val) = serde_json::to_value(&status) {
            state.broadcast("bot.disconnected", val);
        }
        {
            let mut guard = state
                .auto_channel
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.state = AutoChannelState::WaitingForUsers;
            guard.channel_change_at = None;
            guard.disconnect_at = None;
            guard.next_target = None;
        }
        emit_auto_event(
            state,
            "auto_channel.disconnected",
            "Servidor vazio",
            Some(&from),
            None,
        );
    }
}

fn set_error_with_backoff(state: &AppState, generation: u64, reason: &str) {
    {
        let mut guard = state
            .auto_channel
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation == generation {
            guard.retry_seconds = if guard.retry_seconds == 0 {
                5
            } else {
                (guard.retry_seconds * 2).min(300)
            };
            guard.state = AutoChannelState::Error;
            guard.next_target = None;
        }
    }
    emit_auto_event(state, "auto_channel.error", reason, None, None);
}

fn deadline_iso(after_secs: u64) -> String {
    let dt: DateTime<Utc> =
        Utc::now() + chrono::Duration::seconds(i64::try_from(after_secs).unwrap_or(0));
    dt.to_rfc3339()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(client_id: u64, uid: &str, channel_id: &str) -> QueryUser {
        QueryUser {
            client_id,
            uid: uid.to_owned(),
            channel_id: channel_id.to_owned(),
        }
    }

    #[test]
    fn selects_most_populated_non_ignored_channel() {
        let snapshot = QuerySnapshot {
            channels: vec![
                QueryChannel {
                    id: "1".to_owned(),
                    name: "AFK".to_owned(),
                },
                QueryChannel {
                    id: "2".to_owned(),
                    name: "Sala A".to_owned(),
                },
                QueryChannel {
                    id: "3".to_owned(),
                    name: "Sala B".to_owned(),
                },
            ],
            users: vec![
                user(1, "u1", "1"),
                user(2, "u2", "1"),
                user(3, "u3", "2"),
                user(4, "u4", "3"),
                user(5, "u5", "3"),
                user(99, "bot", "2"),
            ],
        };
        let cfg = AutoChannelSettings {
            ignored_channels: vec!["AFK".to_owned()],
            ..AutoChannelSettings::default()
        };

        let (selected, users) =
            select_target_channel(&snapshot, &cfg, Some("bot")).expect("channel");
        assert_eq!(selected.id, "3");
        assert_eq!(users, 2);
    }

    #[test]
    fn enforces_manual_pin_priority_and_disconnects_only_when_server_is_empty() {
        let channels = vec![
            QueryChannel {
                id: "1".to_owned(),
                name: "Sala A".to_owned(),
            },
            QueryChannel {
                id: "2".to_owned(),
                name: "Sala B".to_owned(),
            },
        ];
        let cfg = AutoChannelSettings::default();

        // Channel 1 has 1 user, Channel 2 has 3 users.
        let busy_other = QuerySnapshot {
            channels: channels.clone(),
            users: vec![
                user(1, "u1", "1"),
                user(2, "u2", "2"),
                user(3, "u3", "2"),
                user(4, "u4", "2"),
                user(99, "bot", "1"),
            ],
        };

        // Priority rule: manually pinned channel from frontend stays even when another channel has more users.
        assert_eq!(
            evaluate_connected_policy(&busy_other, &cfg, "1", Some("bot"), Some("1")),
            ConnectedDecision::StayConnected
        );

        // Normal rule (not pinned): moves to channel with more users (never disconnects).
        assert_eq!(
            evaluate_connected_policy(&busy_other, &cfg, "1", Some("bot"), None),
            ConnectedDecision::MoveToMorePopulated {
                id: "2".to_owned(),
                name: "Sala B".to_owned(),
            }
        );

        // Current channel empty, another channel still occupied: move immediately to the occupied channel.
        let current_empty_other_busy = QuerySnapshot {
            channels: channels.clone(),
            users: vec![user(2, "u2", "2"), user(99, "bot", "1")],
        };
        assert_eq!(
            evaluate_connected_policy(&current_empty_other_busy, &cfg, "1", Some("bot"), Some("1")),
            ConnectedDecision::MoveToMorePopulated {
                id: "2".to_owned(),
                name: "Sala B".to_owned(),
            }
        );

        // Entire server empty (0 users in all channels): only now schedule 5-min disconnect.
        let server_empty = QuerySnapshot {
            channels,
            users: vec![user(99, "bot", "1")],
        };
        assert_eq!(
            evaluate_connected_policy(&server_empty, &cfg, "1", Some("bot"), None),
            ConnectedDecision::ScheduleServerEmptyDisconnect
        );
    }

    #[test]
    fn excludes_bot_by_client_id_even_when_own_uid_is_none() {
        let channels = vec![
            QueryChannel {
                id: "1".to_owned(),
                name: "Sala A".to_owned(),
            },
            QueryChannel {
                id: "2".to_owned(),
                name: "Sala B".to_owned(),
            },
        ];
        let cfg = AutoChannelSettings::default();

        // Only the bot itself (clid=42) is online, and own_uid is None (e.g. TS6 UID format mismatch):
        // bot must NOT count itself, so server_users == 0 and disconnect is scheduled.
        let bot_alone = QuerySnapshot {
            channels: channels.clone(),
            users: vec![user(42, "ts6-sha256-uid", "1")],
        };
        assert_eq!(
            evaluate_connected_policy_with_client_id(&bot_alone, &cfg, "1", None, 42, None),
            ConnectedDecision::ScheduleServerEmptyDisconnect
        );

        // Bot (clid=42) alone in Sala A while 1 real user is in Sala B:
        // bot must NOT count itself, so it moves immediately to Sala B.
        let user_in_other = QuerySnapshot {
            channels,
            users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "2")],
        };
        assert_eq!(
            evaluate_connected_policy_with_client_id(&user_in_other, &cfg, "1", None, 42, None),
            ConnectedDecision::MoveToMorePopulated {
                id: "2".to_owned(),
                name: "Sala B".to_owned(),
            }
        );

        // Bot (clid=42) alone in Sala A while the only real user is in an ignored AFK channel:
        // no eligible channel exists, so disconnect timer must be scheduled.
        let only_afk_user = QuerySnapshot {
            channels: vec![
                QueryChannel {
                    id: "1".to_owned(),
                    name: "Sala A".to_owned(),
                },
                QueryChannel {
                    id: "9".to_owned(),
                    name: "AFK".to_owned(),
                },
            ],
            users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "9")],
        };
        let cfg_with_afk = AutoChannelSettings {
            ignored_channels: vec!["AFK".to_owned()],
            ..AutoChannelSettings::default()
        };
        assert_eq!(
            evaluate_connected_policy_with_client_id(
                &only_afk_user,
                &cfg_with_afk,
                "1",
                None,
                42,
                None
            ),
            ConnectedDecision::ScheduleServerEmptyDisconnect
        );

        // Unicode / accented ignored channel name (e.g. "Reunião" vs "reunião"):
        // bot must NOT follow the user into it, and if already inside it (unpinned), must disconnect.
        let accented_ignored = QuerySnapshot {
            channels: vec![
                QueryChannel {
                    id: "1".to_owned(),
                    name: "Sala A".to_owned(),
                },
                QueryChannel {
                    id: "10".to_owned(),
                    name: "Reunião Privada".to_owned(),
                },
            ],
            users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "10")],
        };
        let cfg_accented = AutoChannelSettings {
            ignored_channels: vec!["reunião privada".to_owned()],
            ..AutoChannelSettings::default()
        };
        assert_eq!(
            evaluate_connected_policy_with_client_id(
                &accented_ignored,
                &cfg_accented,
                "1",
                None,
                42,
                None
            ),
            ConnectedDecision::ScheduleServerEmptyDisconnect
        );
        // Even if bot is currently inside the ignored channel with the user (not manually pinned),
        // it must not stay there — it schedules disconnect when no eligible channel exists.
        assert_eq!(
            evaluate_connected_policy_with_client_id(
                &accented_ignored,
                &cfg_accented,
                "10",
                None,
                42,
                None
            ),
            ConnectedDecision::ScheduleServerEmptyDisconnect
        );
    }

    #[test]
    fn resolve_home_channel_falls_back_when_default_channel_unconfigured_or_missing() {
        let channels = vec![
            TsChannel {
                id: "1".to_owned(),
                name: "AFK".to_owned(),
                parent_id: "0".to_owned(),
            },
            TsChannel {
                id: "2".to_owned(),
                name: "SubSala".to_owned(),
                parent_id: "3".to_owned(),
            },
            TsChannel {
                id: "3".to_owned(),
                name: "Lobby".to_owned(),
                parent_id: "0".to_owned(),
            },
        ];
        let ignored = vec!["AFK".to_owned()];

        // Empty default channel -> picks first non-ignored root channel ("Lobby", id=3).
        let fallback = resolve_home_channel(&channels, "", &ignored).expect("fallback channel");
        assert_eq!(fallback.id, "3");
        assert_eq!(fallback.name, "Lobby");

        // Missing configured channel -> falls back cleanly instead of returning None.
        let missing =
            resolve_home_channel(&channels, "Canal Inexistente", &ignored).expect("fallback");
        assert_eq!(missing.id, "3");

        // Configured channel matched case-insensitively by name or ID.
        let by_name = resolve_home_channel(&channels, "subsala", &ignored).expect("by name");
        assert_eq!(by_name.id, "2");
        let by_id = resolve_home_channel(&channels, "2", &ignored).expect("by id");
        assert_eq!(by_id.name, "SubSala");
    }

    #[test]
    fn reconcile_connected_snapshot_uses_udp_when_server_query_glitches_empty() {
        let cfg = AutoChannelSettings::default();
        let channels = vec![QueryChannel {
            id: "1".to_owned(),
            name: "Lobby".to_owned(),
        }];
        let udp_users = vec![user(42, "bot-uid", "1"), user(7, "real-user", "1")];

        // ServerQuery transiently returned 0 users while live UDP still sees real-user.
        let glitch_snap = QuerySnapshot {
            channels: channels.clone(),
            users: vec![user(42, "bot-uid", "1")],
        };
        let reconciled = reconcile_connected_snapshot(
            glitch_snap,
            channels.clone(),
            udp_users.clone(),
            &cfg,
            Some("bot-uid"),
            42,
        );
        assert_eq!(
            count_server_users(&reconciled, &cfg, Some("bot-uid"), 42),
            1,
            "reconciliation must preserve active UDP users when ServerQuery glitches empty"
        );

        // ServerQuery returned empty channel list while UDP has channels + users.
        let empty_channels_snap = QuerySnapshot::default();
        let reconciled_empty = reconcile_connected_snapshot(
            empty_channels_snap,
            channels,
            udp_users,
            &cfg,
            Some("bot-uid"),
            42,
        );
        assert_eq!(reconciled_empty.channels.len(), 1);
        assert_eq!(
            count_server_users(&reconciled_empty, &cfg, Some("bot-uid"), 42),
            1
        );
    }

    #[test]
    fn single_transient_empty_poll_never_exposes_disconnect_status_to_ui() {
        let cfg = AutoChannelSettings {
            enabled: true,
            disconnect_when_empty: true,
            idle_timeout_seconds: 300,
            ..AutoChannelSettings::default()
        };
        let mgr = AutoChannelManager::new(&cfg);
        mgr.manual_connect();
        let now = Instant::now();

        // Poll #1 reports empty server: must NOT show disconnectAt or WaitingIdleTimeout yet.
        {
            let mut guard = mgr.inner.write().expect("lock");
            let ev = apply_connected_decision(
                &mut guard,
                ConnectedDecision::ScheduleServerEmptyDisconnect,
                &cfg,
                "1",
                now,
            );
            assert!(ev.is_none(), "first empty poll must not emit idle_started");
            assert_eq!(guard.state, AutoChannelState::Connected);
            assert!(guard.disconnect_at.is_none());
            assert!(guard.idle_deadline.is_none());
            assert_eq!(guard.consecutive_empty_polls, 1);
        }

        // Next poll sees users again -> counter resets, UI never flashed "leaving".
        {
            let mut guard = mgr.inner.write().expect("lock");
            let ev = apply_connected_decision(
                &mut guard,
                ConnectedDecision::StayConnected,
                &cfg,
                "1",
                now + Duration::from_secs(10),
            );
            assert!(ev.is_none());
            assert_eq!(guard.consecutive_empty_polls, 0);
            assert_eq!(guard.state, AutoChannelState::Connected);
            assert!(guard.disconnect_at.is_none());
        }

        // Two consecutive confirmed empty polls -> now transitions to WaitingIdleTimeout with disconnect_at.
        {
            let mut guard = mgr.inner.write().expect("lock");
            let _ = apply_connected_decision(
                &mut guard,
                ConnectedDecision::ScheduleServerEmptyDisconnect,
                &cfg,
                "1",
                now + Duration::from_secs(20),
            );
            let ev2 = apply_connected_decision(
                &mut guard,
                ConnectedDecision::ScheduleServerEmptyDisconnect,
                &cfg,
                "1",
                now + Duration::from_secs(30),
            );
            assert_eq!(
                ev2.map(|(k, _)| k),
                Some("auto_channel.idle_started"),
                "second consecutive empty poll must confirm idle disconnect schedule"
            );
            assert_eq!(guard.state, AutoChannelState::WaitingIdleTimeout);
            assert!(guard.disconnect_at.is_some());
            assert!(guard.idle_deadline.is_some());
        }
    }

    #[test]
    fn channel_switch_waits_for_poll_interval_seconds_and_cancels_if_users_return() {
        let cfg = AutoChannelSettings {
            enabled: true,
            poll_interval_seconds: 15,
            ..AutoChannelSettings::default()
        };
        let mgr = AutoChannelManager::new(&cfg);
        mgr.manual_connect();
        let t0 = Instant::now();

        // First poll detects a busier channel: must schedule switch after poll_interval_seconds (15 s)
        // instead of moving immediately, and must never set disconnect_at.
        {
            let mut guard = mgr.inner.write().expect("lock");
            let ev = apply_connected_decision(
                &mut guard,
                ConnectedDecision::MoveToMorePopulated {
                    id: "2".to_owned(),
                    name: "Sala B".to_owned(),
                },
                &cfg,
                "1",
                t0,
            );
            assert_eq!(
                ev.map(|(k, _)| k),
                Some("auto_channel.channel_switch_scheduled")
            );
            assert_eq!(guard.state, AutoChannelState::Connected);
            assert!(guard.disconnect_at.is_none());
            assert!(guard.channel_change_at.is_some());
            assert_eq!(guard.next_target.as_deref(), Some("Sala B"));
            let deadline = guard.channel_switch_deadline.expect("switch deadline");
            assert_eq!(deadline.duration_since(t0), Duration::from_secs(15));
        }

        // Another poll 5 s later while still wanting to switch must preserve the original deadline.
        {
            let mut guard = mgr.inner.write().expect("lock");
            let ev = apply_connected_decision(
                &mut guard,
                ConnectedDecision::MoveToMorePopulated {
                    id: "3".to_owned(),
                    name: "Sala C".to_owned(),
                },
                &cfg,
                "1",
                t0 + Duration::from_secs(5),
            );
            assert!(ev.is_none());
            assert_eq!(guard.next_target.as_deref(), Some("Sala C"));
            assert_eq!(
                guard
                    .channel_switch_deadline
                    .expect("deadline")
                    .duration_since(t0),
                Duration::from_secs(15)
            );
        }

        // If users return before the 15 s monitoring interval expires, the switch is cancelled.
        {
            let mut guard = mgr.inner.write().expect("lock");
            let ev = apply_connected_decision(
                &mut guard,
                ConnectedDecision::StayConnected,
                &cfg,
                "1",
                t0 + Duration::from_secs(10),
            );
            assert_eq!(ev.map(|(k, _)| k), Some("auto_channel.idle_cancelled"));
            assert!(guard.channel_switch_deadline.is_none());
            assert!(guard.channel_switch_target.is_none());
            assert!(guard.channel_change_at.is_none());
            assert!(guard.next_target.is_none());
        }
    }
}
