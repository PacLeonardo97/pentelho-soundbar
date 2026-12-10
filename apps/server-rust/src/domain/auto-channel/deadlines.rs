//! Expired join, switch and idle timers and retry backoff.
use super::policy::is_channel_id_ignored;
use super::{
    AppState, AutoChannelState, ConnectedDecision, Instant, broadcast_status_only,
    count_in_channel, emit_auto_event, evaluate_connected_policy_with_client_id, fetch_snapshot,
    ranked_targets_with_client_id, resolve_bot_channel_id,
};

pub(super) async fn check_deadlines(state: &AppState) {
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
pub(super) async fn handle_channel_switch_expired(state: &AppState, generation: u64) {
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
pub(super) async fn handle_join_expired(state: &AppState, generation: u64) {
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
pub(super) async fn handle_idle_expired(state: &AppState, generation: u64) {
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

pub(super) fn set_error_with_backoff(state: &AppState, generation: u64, reason: &str) {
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
