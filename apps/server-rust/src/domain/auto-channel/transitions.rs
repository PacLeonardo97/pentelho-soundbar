//! Connected-state transitions and timer scheduling.
use super::{
    AutoChannelSettings, AutoChannelState, ConnectedDecision, Duration,
    EMPTY_POLL_CONFIRMATION_THRESHOLD, InnerState, Instant, deadline_iso,
};

#[allow(clippy::too_many_lines)]
pub(super) fn apply_connected_decision(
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
