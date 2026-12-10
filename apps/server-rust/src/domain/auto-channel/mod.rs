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

fn deadline_iso(after_secs: u64) -> String {
    let dt: DateTime<Utc> =
        Utc::now() + chrono::Duration::seconds(i64::try_from(after_secs).unwrap_or(0));
    dt.to_rfc3339()
}

mod deadlines;
mod monitor;
mod policy;
mod transitions;
use deadlines::check_deadlines;
use monitor::{broadcast_status_only, emit_auto_event, fetch_snapshot, run_tick};
pub use policy::{
    ConnectedDecision, evaluate_connected_policy, evaluate_connected_policy_with_client_id,
    ranked_targets, ranked_targets_with_client_id, reconcile_connected_snapshot,
    resolve_home_channel, select_target_channel,
};
use policy::{build_status, count_in_channel, resolve_bot_channel_id};
use transitions::apply_connected_decision;

#[cfg(test)]
#[path = "../../../tests/regression/auto_channel/state.rs"]
mod regression_tests;
