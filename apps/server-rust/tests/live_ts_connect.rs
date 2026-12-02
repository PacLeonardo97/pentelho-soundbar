use std::net::SocketAddr;

use soundbot_server::infrastructure::teamspeak::protocol::connection::{
    TsConnectOptions, connect_teamspeak,
};
use soundbot_server::infrastructure::teamspeak::protocol::identity::TsIdentity;
use soundbot_server::infrastructure::teamspeak::voice_address::resolve_voice_address;

#[tokio::test]
#[ignore = "requires live TeamSpeak server via TS_HOST/TS_PORT"]
async fn connects_to_live_teamspeak_server() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("soundbot_server=debug")
        .try_init();
    let host = std::env::var("TS_HOST").expect("TS_HOST");
    let port: u16 = std::env::var("TS_PORT")
        .unwrap_or_else(|_| "9987".to_owned())
        .parse()
        .expect("TS_PORT");
    let password = std::env::var("TS_PASSWORD").unwrap_or_default();
    let channel = std::env::var("TS_CHANNEL").unwrap_or_default();
    let channel_pw = std::env::var("TS_CHANNEL_PASSWORD").unwrap_or_default();

    let resolved = resolve_voice_address(&host, port)
        .await
        .expect("resolve voice address");
    eprintln!("Resolved TeamSpeak address: {resolved}");
    let address: SocketAddr = resolved.parse().expect("socket addr");

    let identity = TsIdentity::generate(10);
    let (handle, clid) = connect_teamspeak(
        identity,
        TsConnectOptions {
            address,
            nickname: "SoundBot Rust Test".to_owned(),
            server_password: password,
            default_channel: channel,
            default_channel_password: channel_pw,
        },
    )
    .await
    .expect("live TeamSpeak connect");

    eprintln!("CONNECTED! client_id={clid}");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let (channels, users, _, current_cid) = handle.snapshot();
    eprintln!(
        "Directory snapshot: channels={}, users={}, current_channel={current_cid:?}",
        channels.len(),
        users.len()
    );
    handle.disconnect().await;
    assert!(clid > 0);
}

#[tokio::test]
#[ignore = "requires live TeamSpeak server + ServerQuery via .env"]
async fn auto_channel_joins_most_populated_channel_live() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("soundbot_server=info")
        .try_init();

    let tmp = tempfile::tempdir().expect("tempdir");
    let mut env = soundbot_server::config::env::Environment::from_process(tmp.path()).expect("env");
    env.storage.database_file = tmp.path().join("test.sqlite");
    env.storage.identity_dir = tmp.path().join("identity");
    env.storage.ensure_dirs().expect("dirs");

    let db = soundbot_server::infrastructure::db::Database::open(&env.storage.database_file)
        .expect("db");
    let state = soundbot_server::app::AppState::new(env, db).expect("state");

    let mut ac_cfg = state.settings.auto_channel();
    ac_cfg.enabled = true;
    ac_cfg.poll_interval_seconds = 2;
    ac_cfg.join_delay_seconds = 1;
    let updated = state
        .settings
        .update_auto_channel(ac_cfg)
        .expect("update ac");
    state.auto_channel.apply_settings(&updated, false);

    soundbot_server::domain::chat_handler::spawn_teamspeak_event_dispatcher(state.clone());
    soundbot_server::domain::auto_channel::AutoChannelManager::spawn_loop(state.clone());

    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let bot = state.teamspeak.status();
        let own_uid = state.teamspeak.own_uid();
        let ac = state.auto_channel.status(
            &state.settings.auto_channel(),
            bot.connected,
            bot.channel_id.clone(),
            own_uid.as_deref(),
        );
        eprintln!(
            "Tick: bot.connected={} bot.cid={:?} ac.state={:?} ac.channel={:?} ({:?}) chUsers={} srvUsers={} reason={:?}",
            bot.connected,
            bot.channel_id,
            ac.state,
            ac.channel_id,
            ac.channel_name,
            ac.channel_users,
            ac.server_users,
            ac.last_reason
        );
        if bot.connected && ac.channel_users > 0 {
            break;
        }
    }

    let bot = state.teamspeak.status();
    let channels = state.teamspeak.channels();
    let users = state.teamspeak.users();
    eprintln!(
        "FINAL: connected={} channel_id={:?} channels={} users={}",
        bot.connected,
        bot.channel_id,
        channels.len(),
        users.len()
    );
    let _ = state.teamspeak.disconnect().await;
    assert!(bot.connected, "expected bot to connect via AutoChannel");
}
