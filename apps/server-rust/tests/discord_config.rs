use std::collections::HashMap;

use soundbot_server::config::discord::DiscordConfig;

#[test]
fn discord_requires_a_token_and_explicit_destination() {
    let mut source = HashMap::from([("DISCORD_BOT_TOKEN".to_owned(), "   ".to_owned())]);
    assert!(DiscordConfig::from_env(&source).unwrap().is_none());

    let token = "fixture-token-do-not-log";
    source.insert("DISCORD_BOT_TOKEN".to_owned(), token.to_owned());
    assert!(DiscordConfig::from_env(&source).is_err());
    source.insert("DISCORD_GUILD_ID".to_owned(), "4096".to_owned());
    source.insert("DISCORD_VOICE_CHANNEL_ID".to_owned(), "0".to_owned());
    assert!(DiscordConfig::from_env(&source).is_err());
    source.insert("DISCORD_VOICE_CHANNEL_ID".to_owned(), "8192".to_owned());
    let config = DiscordConfig::from_env(&source).unwrap().unwrap();
    assert_eq!(config.guild.get(), 4096);
    assert_eq!(config.voice_channel.get(), 8192);
    assert!(config.text_channel.is_none());
    assert_eq!(config.token(), token);
    assert!(!format!("{config:?}").contains(token));
}
