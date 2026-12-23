use std::collections::HashMap;

use soundbot_server::config::discord::DiscordConfig;

#[test]
fn discord_uses_only_a_token_and_redacts_it() {
    let mut source = HashMap::from([("DISCORD_BOT_TOKEN".to_owned(), "   ".to_owned())]);
    assert!(DiscordConfig::from_env(&source).is_none());

    let token = "fixture-token-do-not-log";
    source.insert("DISCORD_BOT_TOKEN".to_owned(), token.to_owned());
    let config = DiscordConfig::from_env(&source).unwrap();
    assert_eq!(config.token(), token);
    assert!(!format!("{config:?}").contains(token));
}

#[test]
fn guild_id_persists_without_duplicates_or_loss_of_precision() {
    use std::num::NonZeroU64;

    use soundbot_server::infrastructure::{db::Database, repositories::discord::record_guild};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    {
        let db = Database::open(&path).unwrap();
        record_guild(&db, NonZeroU64::MAX).unwrap();
        record_guild(&db, NonZeroU64::MAX).unwrap();
    }
    let db = Database::open(&path).unwrap();
    let ids = db
        .with_conn(|conn| {
            conn.prepare("SELECT guild_id FROM discord_guilds")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap();
    assert_eq!(ids, [u64::MAX.to_string()]);
}
