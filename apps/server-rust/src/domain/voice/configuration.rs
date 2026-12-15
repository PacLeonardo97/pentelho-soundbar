use std::time::Duration;

use crate::shared::error::AppResult;
use crate::shared::pagination::{PaginatedResponse, Pagination};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Minimum configurable command listening window after wake-word acknowledgement (seconds).
pub const MIN_WAKE_WORD_TIMEOUT_SECONDS: u32 = 1;
/// Maximum configurable command listening window after wake-word acknowledgement (seconds).
pub const MAX_WAKE_WORD_TIMEOUT_SECONDS: u32 = 60;
/// Default command listening window after wake-word acknowledgement (seconds).
pub const DEFAULT_WAKE_WORD_TIMEOUT_SECONDS: u32 = 6;

/// Clamps `wake_word_timeout_seconds` to the supported domain bounds (`1..=60` seconds).
#[must_use]
pub fn clamp_wake_word_timeout(seconds: u32) -> Duration {
    Duration::from_secs(u64::from(
        seconds.clamp(MIN_WAKE_WORD_TIMEOUT_SECONDS, MAX_WAKE_WORD_TIMEOUT_SECONDS),
    ))
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VoiceRecognitionMode {
    #[default]
    Restricted,
    Free,
}

impl VoiceRecognitionMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Restricted => "restricted",
            Self::Free => "free",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw {
            "free" => Self::Free,
            _ => Self::Restricted,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VoiceMatchType {
    Exact,
    Contains,
    Pattern,
}

impl VoiceMatchType {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Contains => "contains",
            Self::Pattern => "pattern",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw {
            "exact" => Self::Exact,
            "pattern" => Self::Pattern,
            _ => Self::Contains,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceActionParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    pub enabled: bool,
    pub language: String,
    #[serde(default)]
    pub recognition_mode: VoiceRecognitionMode,
    #[serde(default = "default_wake_word_provider")]
    pub wake_word_provider: String,
    #[serde(default = "default_wake_word_model")]
    pub wake_word_model: String,
    pub wake_word: String,
    pub wake_word_sensitivity: f64,
    pub wake_word_timeout_seconds: u32,
    pub stt_provider: String,
    pub stt_model: String,
    #[serde(default = "default_whisper_threads")]
    pub whisper_threads: u8,
    pub tts_enabled: bool,
    pub tts_provider: String,
    pub tts_model: String,
    pub tts_voice: String,
    pub tts_speed: f64,
    pub tts_volume: u8,
    #[serde(default = "default_unrecognized_response_tts")]
    pub unrecognized_response_tts: String,
    #[serde(default = "default_vad_provider")]
    pub vad_provider: String,
    #[serde(default = "default_activation_policy")]
    pub activation_policy: String,
    #[serde(default = "default_true")]
    pub tts_fallback_enabled: bool,
    #[serde(default = "default_max_concurrent_sessions")]
    pub max_concurrent_sessions: u8,
}

fn default_vad_provider() -> String {
    "earshot".to_owned()
}

fn default_activation_policy() -> String {
    "isolated".to_owned()
}

pub(crate) const fn default_max_concurrent_sessions() -> u8 {
    4
}

fn default_wake_word_provider() -> String {
    "vosk".to_owned()
}

fn default_wake_word_model() -> String {
    "vosk-model-small-pt-0.3".to_owned()
}

pub(crate) const fn default_whisper_threads() -> u8 {
    2
}

fn default_unrecognized_response_tts() -> String {
    "não entendi".to_owned()
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            language: "pt-BR".to_owned(),
            recognition_mode: VoiceRecognitionMode::Restricted,
            wake_word_provider: default_wake_word_provider(),
            wake_word_model: default_wake_word_model(),
            wake_word: "Pentelho".to_owned(),
            wake_word_sensitivity: 0.70,
            wake_word_timeout_seconds: DEFAULT_WAKE_WORD_TIMEOUT_SECONDS,
            stt_provider: "vosk".to_owned(),
            stt_model: "vosk-model-small-pt-0.3".to_owned(),
            whisper_threads: default_whisper_threads(),
            tts_enabled: false,
            tts_provider: "piper".to_owned(),
            tts_model: "pt_BR-faber-medium".to_owned(),
            tts_voice: "pt_BR-faber-medium".to_owned(),
            tts_speed: 1.0,
            tts_volume: 80,
            unrecognized_response_tts: default_unrecognized_response_tts(),
            vad_provider: default_vad_provider(),
            activation_policy: default_activation_policy(),
            tts_fallback_enabled: true,
            max_concurrent_sessions: default_max_concurrent_sessions(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTrigger {
    pub id: String,
    pub name: String,
    pub description: String,
    pub phrases: Vec<String>,
    pub match_type: VoiceMatchType,
    pub action: String,
    pub parameters: VoiceActionParameters,
    pub priority: i64,
    pub cooldown_seconds: i64,
    pub min_confidence: f64,
    pub require_wake_word: bool,
    pub permissions: Vec<String>,
    pub response_tts: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTriggerInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub phrases: Vec<String>,
    pub match_type: VoiceMatchType,
    pub action: String,
    #[serde(default)]
    pub parameters: VoiceActionParameters,
    #[serde(default = "default_priority")]
    pub priority: i64,
    #[serde(default = "default_cooldown")]
    pub cooldown_seconds: i64,
    #[serde(default = "default_min_confidence")]
    pub min_confidence: f64,
    #[serde(default = "default_true")]
    pub require_wake_word: bool,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub response_tts: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

pub(crate) const fn default_priority() -> i64 {
    100
}

pub(crate) const fn default_cooldown() -> i64 {
    5
}

pub(crate) const fn default_min_confidence() -> f64 {
    0.75
}

pub(crate) const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VoiceHistoryStatus {
    Simulated,
    Completed,
    Error,
    Ignored,
}

impl VoiceHistoryStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Simulated => "simulated",
            Self::Completed => "completed",
            Self::Error => "error",
            Self::Ignored => "ignored",
        }
    }

    #[must_use]
    pub fn from_db(raw: &str) -> Self {
        match raw {
            "simulated" => Self::Simulated,
            "completed" => Self::Completed,
            "error" => Self::Error,
            _ => Self::Ignored,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceHistoryEntry {
    pub id: String,
    pub trigger_id: Option<String>,
    pub trigger_name: String,
    pub phrase_matched: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spoken_text: Option<String>,
    pub action: Option<String>,
    pub status: VoiceHistoryStatus,
    pub confidence: f64,
    pub latency_ms: i64,
    pub executed_at: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewVoiceHistoryEntry {
    pub trigger_id: Option<String>,
    pub trigger_name: String,
    pub phrase_matched: String,
    pub spoken_text: Option<String>,
    pub action: Option<String>,
    pub status: VoiceHistoryStatus,
    pub confidence: f64,
    pub latency_ms: i64,
    pub error: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredProviderConfigData {
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub voice_id: Option<String>,
    #[serde(default = "default_provider_timeout_ms")]
    pub timeout_ms: u64,
}

pub(crate) const fn default_provider_timeout_ms() -> u64 {
    8_000
}

#[derive(Debug, Clone)]
pub struct StoredProviderConfig {
    pub category: String,
    pub provider_id: String,
    pub enabled: bool,
    pub data: StoredProviderConfigData,
    pub updated_at: String,
}

/// Persistence contract shared by HTTP consumers and the voice orchestrator.
pub trait VoiceRepository: Send + Sync {
    fn get_settings(&self) -> AppResult<VoiceSettings>;
    fn save_settings(&self, settings: &VoiceSettings) -> AppResult<VoiceSettings>;
    fn list_triggers(&self) -> AppResult<Vec<VoiceTrigger>>;
    fn get_trigger(&self, id: &str) -> AppResult<Option<VoiceTrigger>>;
    fn create_trigger(&self, input: &VoiceTriggerInput) -> AppResult<VoiceTrigger>;
    fn update_trigger(
        &self,
        id: &str,
        input: &VoiceTriggerInput,
    ) -> AppResult<Option<VoiceTrigger>>;
    fn set_trigger_enabled(&self, id: &str, enabled: bool) -> AppResult<Option<VoiceTrigger>>;
    fn duplicate_trigger(&self, id: &str) -> AppResult<Option<VoiceTrigger>>;
    fn delete_trigger(&self, id: &str) -> AppResult<bool>;
    fn record_history(&self, entry: &NewVoiceHistoryEntry) -> AppResult<VoiceHistoryEntry>;
    fn list_history(
        &self,
        pagination: Pagination,
    ) -> AppResult<PaginatedResponse<VoiceHistoryEntry>>;
    fn last_recognized_at(&self) -> AppResult<Option<String>>;
    fn get_provider_config(
        &self,
        category: &str,
        provider_id: &str,
    ) -> AppResult<Option<StoredProviderConfig>>;
    fn save_provider_config(
        &self,
        category: &str,
        provider_id: &str,
        enabled: bool,
        data: &StoredProviderConfigData,
    ) -> AppResult<StoredProviderConfig>;
}

impl std::fmt::Debug for StoredProviderConfigData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredProviderConfigData")
            .field("enabled_credentials", &self.api_key.is_some())
            .field("endpoint_url", &"[REDACTED]")
            .field("region", &self.region)
            .field("voice_id", &self.voice_id)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}
