//! `TeamSpeak` snapshots, presence events and polling orchestration.
use super::policy::is_excluded_user;
use super::{
    AppState, AutoChannelSettings, AutoChannelState, Duration, HashMap, Instant, QueryChannel,
    QueryConfig, QuerySnapshot, QueryUser, apply_connected_decision, build_status, deadline_iso,
    evaluate_connected_policy_with_client_id, fetch_server_query_snapshot, json,
    ranked_targets_with_client_id, reconcile_connected_snapshot, resolve_bot_channel_id,
};

pub(super) fn live_udp_snapshot(state: &AppState) -> (Vec<QueryChannel>, Vec<QueryUser>) {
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

pub(super) async fn fetch_snapshot(state: &AppState) -> Result<QuerySnapshot, String> {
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

pub(super) fn emit_auto_event(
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

pub(super) fn broadcast_status_only(state: &AppState) {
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
pub(super) async fn run_tick(state: &AppState) {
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

pub(super) fn emit_presence_changes(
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
