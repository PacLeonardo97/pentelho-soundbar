use std::fmt;
use std::str::FromStr;

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::shared::error::AppError;

/// Returns the current UTC timestamp formatted as ISO-8601 with millisecond precision (`...Z`).
#[must_use]
pub fn now_utc_iso_ms() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Generates a time-ordered UUID v7 string for new domain records.
#[must_use]
pub fn new_uuid_v7() -> String {
    Uuid::now_v7().to_string()
}

/// High-level event category in the unified `history` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HistoryCategory {
    Sound,
    Music,
    Video,
    Voice,
    Tts,
    Bot,
}

impl HistoryCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Music => "music",
            Self::Video => "video",
            Self::Voice => "voice",
            Self::Tts => "tts",
            Self::Bot => "bot",
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::Sound,
        Self::Music,
        Self::Video,
        Self::Voice,
        Self::Tts,
        Self::Bot,
    ];
}

impl fmt::Display for HistoryCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HistoryCategory {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "sound" => Ok(Self::Sound),
            "music" => Ok(Self::Music),
            "video" => Ok(Self::Video),
            "voice" => Ok(Self::Voice),
            "tts" => Ok(Self::Tts),
            "bot" => Ok(Self::Bot),
            other => Err(AppError::bad_request(format!(
                "Categoria de histórico inválida: '{other}'"
            ))),
        }
    }
}

/// Typed lifecycle status in the unified `history` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HistoryStatus {
    Pending,
    Playing,
    Completed,
    Stopped,
    Cancelled,
    Interrupted,
    Error,
    Ignored,
    Simulated,
}

impl HistoryStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Playing => "playing",
            Self::Completed => "completed",
            Self::Stopped => "stopped",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
            Self::Error => "error",
            Self::Ignored => "ignored",
            Self::Simulated => "simulated",
        }
    }

    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed
                | Self::Stopped
                | Self::Cancelled
                | Self::Interrupted
                | Self::Error
                | Self::Ignored
                | Self::Simulated
        )
    }

    /// Validates whether transitioning from `self` to `next` is a valid lifecycle transition.
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        if matches!((self, next), (a, b) if a as u8 == b as u8) {
            return true;
        }
        match self {
            Self::Pending => matches!(
                next,
                Self::Playing | Self::Completed | Self::Cancelled | Self::Error | Self::Ignored
            ),
            Self::Playing => matches!(
                next,
                Self::Completed | Self::Stopped | Self::Cancelled | Self::Interrupted | Self::Error
            ),
            _ => false,
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::Pending,
        Self::Playing,
        Self::Completed,
        Self::Stopped,
        Self::Cancelled,
        Self::Interrupted,
        Self::Error,
        Self::Ignored,
        Self::Simulated,
    ];
}

impl fmt::Display for HistoryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HistoryStatus {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pending" | "queued" => Ok(Self::Pending),
            "playing" => Ok(Self::Playing),
            "completed" => Ok(Self::Completed),
            "stopped" => Ok(Self::Stopped),
            "cancelled" => Ok(Self::Cancelled),
            "interrupted" => Ok(Self::Interrupted),
            "error" => Ok(Self::Error),
            "ignored" => Ok(Self::Ignored),
            "simulated" => Ok(Self::Simulated),
            other => Err(AppError::bad_request(format!(
                "Status de histórico inválido: '{other}'"
            ))),
        }
    }
}

/// Playback destination adapter for unified queue and history records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MediaTarget {
    #[default]
    #[serde(rename = "teamspeak")]
    TeamSpeak,
    Discord,
    Web,
}

impl MediaTarget {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TeamSpeak => "teamspeak",
            Self::Discord => "discord",
            Self::Web => "web",
        }
    }

    /// Maps the logical playback target to the registered `AudioDistributor` adapter name.
    #[must_use]
    pub const fn audio_adapter_name(self) -> &'static str {
        match self {
            Self::TeamSpeak => "teamspeak",
            Self::Discord => "discord",
            Self::Web => "browser",
        }
    }

    #[must_use]
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "discord" => Self::Discord,
            "web" | "browser" => Self::Web,
            _ => Self::TeamSpeak,
        }
    }
}

impl fmt::Display for MediaTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MediaTarget {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "teamspeak" => Ok(Self::TeamSpeak),
            "discord" => Ok(Self::Discord),
            "web" | "browser" => Ok(Self::Web),
            other => Err(AppError::bad_request(format!(
                "Destino de reprodução inválido: '{other}' (use teamspeak, discord ou web)"
            ))),
        }
    }
}

/// Origin of a history event or media queue request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HistorySource {
    Teamspeak,
    Web,
    Api,
    Event,
    Voice,
    System,
}

impl HistorySource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Teamspeak => "teamspeak",
            Self::Web => "web",
            Self::Api => "api",
            Self::Event => "event",
            Self::Voice => "voice",
            Self::System => "system",
        }
    }

    #[must_use]
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "teamspeak" => Self::Teamspeak,
            "api" => Self::Api,
            "event" => Self::Event,
            "voice" => Self::Voice,
            "system" => Self::System,
            _ => Self::Web,
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::Teamspeak,
        Self::Web,
        Self::Api,
        Self::Event,
        Self::Voice,
        Self::System,
    ];
}

impl fmt::Display for HistorySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Category-specific typed metadata stored in `history.metadata_json`.
/// Never duplicates top-level `history` columns (`category`, `action`, `provider`, `status`, etc.).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HistoryMetadata {
    Sound {
        #[serde(skip_serializing_if = "Option::is_none")]
        sound_id: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sound_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_id: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<i64>,
    },
    Music {
        #[serde(skip_serializing_if = "Option::is_none")]
        track_id: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        artist: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_name: Option<String>,
    },
    Video {
        video: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        command_name: Option<String>,
    },
    Voice {
        #[serde(skip_serializing_if = "Option::is_none")]
        trigger_id: Option<String>,
        phrase_matched: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        spoken_text: Option<String>,
        confidence: f64,
        latency_ms: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        stt_provider: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stt_model: Option<String>,
    },
    Tts {
        text_length: usize,
        #[serde(skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
        latency_ms: i64,
    },
    Bot {
        #[serde(skip_serializing_if = "Option::is_none")]
        target_channel_name: Option<String>,
    },
    Empty {},
}

impl HistoryMetadata {
    /// Serializes typed metadata to a guaranteed JSON object string.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

/// Sanitizes error messages before persisting to `history.error_message` to prevent leaking
/// secrets, bearer tokens, or overly long stack traces.
#[must_use]
pub fn sanitize_history_error(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("authorization:")
        || lower.contains("bearer ")
        || lower.contains("password=")
        || lower.contains("jwt_secret")
        || lower.contains("client_secret")
    {
        return "Erro interno (detalhes sensíveis omitidos)".to_owned();
    }
    trimmed.chars().take(500).collect()
}

/// Input payload for creating a new record in `history`.
#[derive(Debug, Clone)]
pub struct NewHistoryEntry {
    pub category: HistoryCategory,
    pub action: String,
    pub status: HistoryStatus,
    pub title: String,
    pub resource_id: Option<String>,
    pub queue_item_id: Option<String>,
    pub correlation_id: Option<String>,
    pub requested_by: String,
    pub requested_name: Option<String>,
    pub source: HistorySource,
    pub target_adapter: MediaTarget,
    pub channel_id: Option<String>,
    pub provider: Option<String>,
    pub error_message: Option<String>,
    pub metadata: HistoryMetadata,
}

/// Filter parameters for querying the unified `history` table.
#[derive(Debug, Clone, Default)]
pub struct HistoryFilter {
    pub category: Option<HistoryCategory>,
    pub action: Option<String>,
    pub provider: Option<String>,
    pub status: Option<HistoryStatus>,
    pub requested_by: Option<String>,
    pub target_adapter: Option<MediaTarget>,
    pub correlation_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Persisted record returned from the unified `history` table.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct HistoryEntry {
    pub id: String,
    pub category: String,
    /// Alias for `category` kept for existing frontend consumers.
    pub kind: String,
    pub action: String,
    pub status: String,
    pub title: String,
    pub resource_id: Option<String>,
    pub queue_item_id: Option<String>,
    pub correlation_id: Option<String>,
    pub requested_by: String,
    pub requested_name: Option<String>,
    pub source: String,
    pub target_adapter: String,
    pub channel_id: Option<String>,
    pub provider: Option<String>,
    pub error_message: Option<String>,
    pub metadata: Value,
    pub created_at: String,
    /// Alias for `created_at` kept for existing frontend consumers.
    pub played_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub updated_at: String,
    /// Convenience flattened fields for UI list rows.
    pub artist: Option<String>,
    pub command_name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_status_transitions_and_error_sanitization() {
        assert!(HistoryStatus::Pending.can_transition_to(HistoryStatus::Playing));
        assert!(HistoryStatus::Playing.can_transition_to(HistoryStatus::Completed));
        assert!(HistoryStatus::Playing.can_transition_to(HistoryStatus::Stopped));
        assert!(HistoryStatus::Playing.can_transition_to(HistoryStatus::Error));
        assert!(!HistoryStatus::Completed.can_transition_to(HistoryStatus::Playing));
        assert!(!HistoryStatus::Error.can_transition_to(HistoryStatus::Pending));

        assert_eq!(
            sanitize_history_error("Authorization: Bearer super-secret-token"),
            "Erro interno (detalhes sensíveis omitidos)"
        );
        assert_eq!(
            sanitize_history_error("Música não encontrada"),
            "Música não encontrada"
        );
    }
}
