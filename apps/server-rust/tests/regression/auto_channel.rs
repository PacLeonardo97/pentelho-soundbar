use soundbot_server::config::settings::AutoChannelSettings;
use soundbot_server::domain::auto_channel::*;

fn user(client_id: u64, uid: &str, channel_id: &str) -> QueryUser {
    QueryUser {
        client_id,
        uid: uid.to_owned(),
        channel_id: channel_id.to_owned(),
    }
}

#[test]
fn excludes_bot_by_client_id_even_when_own_uid_is_none() {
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

    // Only the bot itself (clid=42) is online, and own_uid is None (e.g. TS6 UID format mismatch):
    // bot must NOT count itself, so server_users == 0 and disconnect is scheduled.
    let bot_alone = QuerySnapshot {
        channels: channels.clone(),
        users: vec![user(42, "ts6-sha256-uid", "1")],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&bot_alone, &cfg, "1", None, 42, None),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );

    // Bot (clid=42) alone in Sala A while 1 real user is in Sala B:
    // bot must NOT count itself, so it moves immediately to Sala B.
    let user_in_other = QuerySnapshot {
        channels,
        users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "2")],
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(&user_in_other, &cfg, "1", None, 42, None),
        ConnectedDecision::MoveToMorePopulated {
            id: "2".to_owned(),
            name: "Sala B".to_owned(),
        }
    );

    // Bot (clid=42) alone in Sala A while the only real user is in an ignored AFK channel:
    // no eligible channel exists, so disconnect timer must be scheduled.
    let only_afk_user = QuerySnapshot {
        channels: vec![
            QueryChannel {
                id: "1".to_owned(),
                name: "Sala A".to_owned(),
            },
            QueryChannel {
                id: "9".to_owned(),
                name: "AFK".to_owned(),
            },
        ],
        users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "9")],
    };
    let cfg_with_afk = AutoChannelSettings {
        ignored_channels: vec!["AFK".to_owned()],
        ..AutoChannelSettings::default()
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(
            &only_afk_user,
            &cfg_with_afk,
            "1",
            None,
            42,
            None
        ),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );

    // Unicode / accented ignored channel name (e.g. "Reunião" vs "reunião"):
    // bot must NOT follow the user into it, and if already inside it (unpinned), must disconnect.
    let accented_ignored = QuerySnapshot {
        channels: vec![
            QueryChannel {
                id: "1".to_owned(),
                name: "Sala A".to_owned(),
            },
            QueryChannel {
                id: "10".to_owned(),
                name: "Reunião Privada".to_owned(),
            },
        ],
        users: vec![user(42, "ts6-sha256-uid", "1"), user(7, "real-user", "10")],
    };
    let cfg_accented = AutoChannelSettings {
        ignored_channels: vec!["reunião privada".to_owned()],
        ..AutoChannelSettings::default()
    };
    assert_eq!(
        evaluate_connected_policy_with_client_id(
            &accented_ignored,
            &cfg_accented,
            "1",
            None,
            42,
            None
        ),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );
    // Even if bot is currently inside the ignored channel with the user (not manually pinned),
    // it must not stay there — it schedules disconnect when no eligible channel exists.
    assert_eq!(
        evaluate_connected_policy_with_client_id(
            &accented_ignored,
            &cfg_accented,
            "10",
            None,
            42,
            None
        ),
        ConnectedDecision::ScheduleServerEmptyDisconnect
    );
}
