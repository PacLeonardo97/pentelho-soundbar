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
fn bot_never_follows_user_into_ignored_channel_by_id_or_unicode_name() {
    let snapshot = QuerySnapshot {
        channels: vec![
            channel("1", "Lobby"),
            channel("9", "AFK"),
            channel("10", "  Reunião Privada  "),
        ],
        users: vec![
            user(42, "bot-uid", "1"),
            user(7, "u1", "9"),
            user(8, "u2", "10"),
        ],
    };
    let cfg = AutoChannelSettings {
        ignored_channels: vec!["9".to_owned(), "reunião privada".to_owned()],
        ..AutoChannelSettings::default()
    };

    // Neither ignored channel (matched by ID "9" or accented/trimmed name) may be targeted.
    assert_eq!(
        ranked_targets_with_client_id(&snapshot, &cfg, None, 42).len(),
        0
    );

    // Because no eligible channel has users, disconnect countdown must be scheduled.
    assert_eq!(
        evaluate_connected_policy_with_client_id(&snapshot, &cfg, "1", None, 42, None),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );
}

#[test]
fn bot_exits_ignored_channel_when_not_manually_pinned() {
    let channels = vec![channel("1", "Sala Livre"), channel("10", "Não Perturbe")];
    let cfg = AutoChannelSettings {
        ignored_channels: vec!["não perturbe".to_owned()],
        ..AutoChannelSettings::default()
    };

    // Bot is inside ignored channel "10" with a user, while Sala Livre "1" has another user:
    // must immediately leave the ignored channel and move to Sala Livre.
    let other_eligible = QuerySnapshot {
        channels: channels.clone(),
        users: vec![
            user(42, "bot-uid", "10"),
            user(7, "u-ignored", "10"),
            user(8, "u-eligible", "1"),
        ],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&other_eligible, &cfg, "10", None, 42, None),
        ConnectedDecision::MoveToMorePopulated {
            id: "1".to_owned(),
            name: "Sala Livre".to_owned(),
        }
    );

    // Bot is inside ignored channel "10" with a user and NO other eligible channel has users:
    // must NOT stay in the ignored channel — must schedule disconnect.
    let only_ignored = QuerySnapshot {
        channels,
        users: vec![user(42, "bot-uid", "10"), user(7, "u-ignored", "10")],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&only_ignored, &cfg, "10", None, 42, None),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );

    // Priority rule: if the user explicitly moved the bot to channel "10" from the frontend,
    // keep the bot there while >= 1 user remains.
    assert_eq!(
        evaluate_connected_policy_with_client_id(&only_ignored, &cfg, "10", None, 42, Some("10")),
        ConnectedDecision::StayConnected
    );
}
