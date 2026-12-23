//! Optional configuration for the explicitly authorized Discord destination.

use std::{collections::HashMap, num::NonZeroU64};

use crate::shared::error::{AppError, AppResult};

#[derive(Clone)]
pub struct DiscordConfig {
    token: String,
    pub guild: NonZeroU64,
    pub voice_channel: NonZeroU64,
    pub text_channel: Option<NonZeroU64>,
}

impl DiscordConfig {
    /// A blank token leaves the Discord adapter disabled.
    pub fn from_env(source: &HashMap<String, String>) -> AppResult<Option<Self>> {
        let Some(token) = source
            .get("DISCORD_BOT_TOKEN")
            .filter(|token| !token.trim().is_empty())
        else {
            return Ok(None);
        };
        let id = |key: &str| {
            source
                .get(key)
                .map(String::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value.parse::<NonZeroU64>().map_err(|_| {
                        AppError::bad_request(format!("{key} deve conter um ID Discord válido"))
                    })
                })
                .transpose()
        };
        let required = |key: &str| {
            id(key)?
                .ok_or_else(|| AppError::bad_request(format!("Defina {key} para usar o Discord")))
        };

        Ok(Some(Self {
            token: token.trim().to_owned(),
            guild: required("DISCORD_GUILD_ID")?,
            voice_channel: required("DISCORD_VOICE_CHANNEL_ID")?,
            text_channel: id("DISCORD_TEXT_CHANNEL_ID")?,
        }))
    }

    /// The token is only for server-side bot authentication.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl std::fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordConfig")
            .field("guild", &self.guild)
            .field("voice_channel", &self.voice_channel)
            .field("text_channel", &self.text_channel)
            .finish_non_exhaustive()
    }
}
