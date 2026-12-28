//! Optional Discord bot and Activity credentials. Destinations come from authenticated events.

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

/// Optional Discord Activity `OAuth2` configuration (disabled by default).
#[derive(Clone)]
pub struct DiscordActivityConfig {
    client_id: String,
    client_secret: String,
}

impl DiscordActivityConfig {
    /// Returns `Some` only when `DISCORD_ACTIVITY_ENABLED=true` (or `1`) and both
    /// `DISCORD_ACTIVITY_CLIENT_ID` and `DISCORD_ACTIVITY_CLIENT_SECRET` are non-empty.
    pub fn from_env(source: &HashMap<String, String>) -> Option<Self> {
        let enabled = source.get("DISCORD_ACTIVITY_ENABLED").is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        });
        if !enabled {
            return None;
        }
        let client_id = source.get("DISCORD_ACTIVITY_CLIENT_ID")?.trim();
        let client_secret = source.get("DISCORD_ACTIVITY_CLIENT_SECRET")?.trim();
        if client_id.is_empty() || client_secret.is_empty() {
            return None;
        }
        Some(Self {
            client_id: client_id.to_owned(),
            client_secret: client_secret.to_owned(),
        })
    }

    #[must_use]
    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    #[must_use]
    pub fn client_secret(&self) -> &str {
        &self.client_secret
    }
}

impl std::fmt::Debug for DiscordActivityConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordActivityConfig")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}
