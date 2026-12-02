use std::sync::{Arc, RwLock};

use serde::Serialize;
use utoipa::ToSchema;

use crate::config::settings::{AutoChannelSettings, SelectionStrategy};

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

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AutoChannelStatusSnapshot {
    pub enabled: bool,
    pub running: bool,
    pub state: AutoChannelState,
    pub target_channel_id: Option<String>,
    pub target_channel_name: Option<String>,
    pub active_users: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
struct InnerState {
    state: AutoChannelState,
    running: bool,
    target_channel_id: Option<String>,
    target_channel_name: Option<String>,
    active_users: usize,
    last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AutoChannelManager {
    inner: Arc<RwLock<InnerState>>,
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
                running: false,
                target_channel_id: None,
                target_channel_name: None,
                active_users: 0,
                last_error: None,
            })),
        }
    }

    pub fn manual_connect(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.state = AutoChannelState::Connected;
        guard.last_error = None;
    }

    pub fn manual_disconnect(&self) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.state = AutoChannelState::ManuallyDisconnected;
        guard.target_channel_id = None;
        guard.target_channel_name = None;
        guard.active_users = 0;
    }

    pub fn apply_settings(&self, cfg: &AutoChannelSettings) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !cfg.enabled {
            guard.state = AutoChannelState::Disabled;
        } else if guard.state == AutoChannelState::Disabled {
            guard.state = AutoChannelState::WaitingForUsers;
        }
    }

    pub fn status(&self, cfg: &AutoChannelSettings) -> AutoChannelStatusSnapshot {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        AutoChannelStatusSnapshot {
            enabled: cfg.enabled,
            running: guard.running,
            state: guard.state,
            target_channel_id: guard.target_channel_id.clone(),
            target_channel_name: guard.target_channel_name.clone(),
            active_users: guard.active_users,
            last_error: guard.last_error.clone(),
        }
    }
}

/// Pure channel selection algorithm matching `auto-channel.ts`:
/// filters ignored UIDs and ignored channels, then picks either the channel
/// with the most active users or the first available channel.
pub fn select_target_channel(
    snapshot: &QuerySnapshot,
    cfg: &AutoChannelSettings,
    bot_uid: Option<&str>,
) -> Option<(QueryChannel, usize)> {
    let mut counts: Vec<(QueryChannel, usize)> = snapshot
        .channels
        .iter()
        .filter(|ch| {
            !cfg.ignored_channels
                .iter()
                .any(|ig| ig == &ch.id || ig.eq_ignore_ascii_case(&ch.name))
        })
        .map(|ch| {
            let count = snapshot
                .users
                .iter()
                .filter(|u| {
                    u.channel_id == ch.id
                        && Some(u.uid.as_str()) != bot_uid
                        && !cfg.ignored_uids.iter().any(|ig| ig == &u.uid)
                })
                .count();
            (ch.clone(), count)
        })
        .filter(|(_, count)| *count > 0)
        .collect();

    if counts.is_empty() {
        return None;
    }

    match cfg.selection_strategy {
        SelectionStrategy::MostUsers => {
            counts.sort_by_key(|a| std::cmp::Reverse(a.1));
            counts.into_iter().next()
        }
        SelectionStrategy::FirstAvailable => counts.into_iter().next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                QueryUser {
                    uid: "u1".to_owned(),
                    channel_id: "1".to_owned(),
                },
                QueryUser {
                    uid: "u2".to_owned(),
                    channel_id: "1".to_owned(),
                },
                QueryUser {
                    uid: "u3".to_owned(),
                    channel_id: "2".to_owned(),
                },
                QueryUser {
                    uid: "u4".to_owned(),
                    channel_id: "3".to_owned(),
                },
                QueryUser {
                    uid: "u5".to_owned(),
                    channel_id: "3".to_owned(),
                },
                QueryUser {
                    uid: "bot".to_owned(),
                    channel_id: "2".to_owned(),
                },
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
}
