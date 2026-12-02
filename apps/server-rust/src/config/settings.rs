use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplicationSettings {
    pub bot_name: String,
    pub channel: String,
    pub volume: u8,
    pub music_volume: u8,
    pub prefix: String,
    pub tts_enabled: bool,
    pub tts_provider: String,
    pub tts_language: String,
    pub music_enabled: bool,
    pub youtube_enabled: bool,
    pub youtube_music_enabled: bool,
    pub spotify_enabled: bool,
    pub spotify_market: String,
    pub torrent_enabled: bool,
    pub video_enabled: bool,
    pub video_local_enabled: bool,
    pub video_youtube_enabled: bool,
    pub video_max_storage_size_gb: u32,
}

impl Default for ApplicationSettings {
    fn default() -> Self {
        Self {
            bot_name: "Soundboard Bot Leonardo".to_owned(),
            channel: String::new(),
            volume: 50,
            music_volume: 20,
            prefix: "!pentelho".to_owned(),
            tts_enabled: false,
            tts_provider: String::new(),
            tts_language: "pt-BR".to_owned(),
            music_enabled: true,
            youtube_enabled: true,
            youtube_music_enabled: true,
            spotify_enabled: false,
            spotify_market: "BR".to_owned(),
            torrent_enabled: true,
            video_enabled: true,
            video_local_enabled: true,
            video_youtube_enabled: true,
            video_max_storage_size_gb: 50,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionStrategy {
    MostUsers,
    FirstAvailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutoChannelSettings {
    pub enabled: bool,
    pub idle_timeout_seconds: u32,
    pub join_delay_seconds: u32,
    pub poll_interval_seconds: u32,
    pub disconnect_when_empty: bool,
    pub selection_strategy: SelectionStrategy,
    pub ignored_channels: Vec<String>,
    pub ignored_uids: Vec<String>,
    pub resume_playback_on_reconnect: bool,
}

impl Default for AutoChannelSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_timeout_seconds: 300,
            join_delay_seconds: 30,
            poll_interval_seconds: 10,
            disconnect_when_empty: true,
            selection_strategy: SelectionStrategy::MostUsers,
            ignored_channels: Vec::new(),
            ignored_uids: Vec::new(),
            resume_playback_on_reconnect: false,
        }
    }
}
