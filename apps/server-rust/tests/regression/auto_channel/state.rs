use super::policy::count_server_users;
use super::*;

fn user(client_id: u64, uid: &str, channel_id: &str) -> QueryUser {
    QueryUser {
        client_id,
        uid: uid.to_owned(),
        channel_id: channel_id.to_owned(),
    }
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
