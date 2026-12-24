//! Optional Discord bot credential. Destinations come from authenticated events.

use std::collections::HashMap;

#[derive(Clone)]
pub struct DiscordConfig {
    token: String,
}

impl DiscordConfig {
    /// A blank token leaves the Discord adapter disabled.
    pub fn from_env(source: &HashMap<String, String>) -> Option<Self> {
        let token = source.get("DISCORD_BOT_TOKEN")?.trim();
        (!token.is_empty()).then(|| Self {
            token: token.to_owned(),
        })
    }

    /// The token is only for server-side bot authentication.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl std::fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordConfig").finish_non_exhaustive()
    }
}
