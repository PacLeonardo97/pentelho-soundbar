//! Channel eligibility, ranking, presence reconciliation and status projection.
use super::{
    AutoChannelSettings, AutoChannelStatusSnapshot, InnerState, QueryChannel, QuerySnapshot,
    QueryUser, SelectionStrategy, TsChannel,
};

pub(super) fn is_excluded_user(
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

pub(super) fn resolve_bot_channel_id(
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

pub(super) fn build_status(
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

pub(super) fn count_server_users(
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

pub(super) fn is_channel_ignored(ch: &QueryChannel, ignored_channels: &[String]) -> bool {
    let ch_id = ch.id.trim();
    let ch_name_lower = ch.name.trim().to_lowercase();
    ignored_channels.iter().any(|raw| {
        let ig = raw.trim();
        !ig.is_empty() && (ig == ch_id || ig.to_lowercase() == ch_name_lower)
    })
}

pub(super) fn is_channel_id_ignored(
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

pub(super) fn count_in_channel(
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

pub(super) fn numeric_id_cmp(a: &str, b: &str) -> std::cmp::Ordering {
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
