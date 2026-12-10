use soundbot_server::config::settings::AutoChannelSettings;
use soundbot_server::domain::auto_channel::*;
use soundbot_server::infrastructure::teamspeak::client::TsChannel;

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

    let (selected, users) = select_target_channel(&snapshot, &cfg, Some("bot")).expect("channel");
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
    let missing = resolve_home_channel(&channels, "Canal Inexistente", &ignored).expect("fallback");
    assert_eq!(missing.id, "3");

    // Configured channel matched case-insensitively by name or ID.
    let by_name = resolve_home_channel(&channels, "subsala", &ignored).expect("by name");
    assert_eq!(by_name.id, "2");
    let by_id = resolve_home_channel(&channels, "2", &ignored).expect("by id");
    assert_eq!(by_id.name, "SubSala");
}
