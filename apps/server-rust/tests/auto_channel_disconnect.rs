use soundbot_server::config::settings::AutoChannelSettings;
use soundbot_server::domain::auto_channel::{
    ConnectedDecision, QueryChannel, QuerySnapshot, QueryUser,
    evaluate_connected_policy_with_client_id, ranked_targets_with_client_id,
};

fn channel(id: &str, name: &str) -> QueryChannel {
    QueryChannel {
        id: id.to_owned(),
        name: name.to_owned(),
    }
}

fn user(client_id: u64, uid: &str, channel_id: &str) -> QueryUser {
    QueryUser {
        client_id,
        uid: uid.to_owned(),
        channel_id: channel_id.to_owned(),
    }
}

#[test]
fn bot_alone_schedules_disconnect_even_when_own_uid_is_unavailable() {
    let snapshot = QuerySnapshot {
        channels: vec![channel("1", "Lobby"), channel("2", "Games")],
        // ServerQuery returns the bot itself (client_id=42) with a TS6 UID that does not match own_uid.
        users: vec![user(42, "ts6-sha256-bot-uid", "1")],
    };
    let cfg = AutoChannelSettings::default();

    // Bot must never count itself as a real user.
    assert_eq!(
        ranked_targets_with_client_id(&snapshot, &cfg, None, 42).len(),
        0
    );
    assert_eq!(
        evaluate_connected_policy_with_client_id(&snapshot, &cfg, "1", None, 42, None),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );
}

#[test]
fn bot_moves_immediately_when_current_channel_empties_and_other_channel_has_users() {
    let snapshot = QuerySnapshot {
        channels: vec![channel("1", "Sala A"), channel("2", "Sala B")],
        // Bot (clid=42) is alone in Sala A while a single real user moved to Sala B.
        users: vec![user(42, "ts6-bot-uid", "1"), user(7, "real-user-1", "2")],
    };
    let cfg = AutoChannelSettings::default();

    assert_eq!(
        evaluate_connected_policy_with_client_id(&snapshot, &cfg, "1", None, 42, None),
        ConnectedDecision::MoveToMorePopulated {
            id: "2".to_owned(),
            name: "Sala B".to_owned(),
        }
    );
}

#[test]
fn manual_frontend_pin_overrides_most_users_while_users_remain_and_releases_when_empty() {
    let channels = vec![channel("1", "Sala A"), channel("2", "Sala B")];
    let cfg = AutoChannelSettings::default();

    // 1 real user in pinned Sala A, 4 real users in Sala B: priority manual pin keeps bot in Sala A.
    let pinned_with_user = QuerySnapshot {
        channels: channels.clone(),
        users: vec![
            user(42, "bot-uid", "1"),
            user(1, "u1", "1"),
            user(2, "u2", "2"),
            user(3, "u3", "2"),
            user(4, "u4", "2"),
            user(5, "u5", "2"),
        ],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&pinned_with_user, &cfg, "1", None, 42, Some("1")),
        ConnectedDecision::StayConnected
    );

    // Without manual pin, normal MostUsers rule moves to Sala B immediately.
    assert_eq!(
        evaluate_connected_policy_with_client_id(&pinned_with_user, &cfg, "1", None, 42, None),
        ConnectedDecision::MoveToMorePopulated {
            id: "2".to_owned(),
            name: "Sala B".to_owned(),
        }
    );

    // Once the pinned channel becomes empty (0 real users), bot leaves and moves to Sala B.
    let pinned_now_empty = QuerySnapshot {
        channels,
        users: vec![user(42, "bot-uid", "1"), user(2, "u2", "2")],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&pinned_now_empty, &cfg, "1", None, 42, Some("1")),
        ConnectedDecision::MoveToMorePopulated {
            id: "2".to_owned(),
            name: "Sala B".to_owned(),
        }
    );
}
