use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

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

const fn default_max_concurrent_sessions() -> u8 {
    4
}

fn default_wake_word_provider() -> String {
    "vosk".to_owned()
}

fn default_wake_word_model() -> String {
    "vosk-model-small-pt-0.3".to_owned()
}

const fn default_whisper_threads() -> u8 {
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
            wake_word_timeout_seconds: 6,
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

const fn default_priority() -> i64 {
    100
}

const fn default_cooldown() -> i64 {
    5
}

const fn default_min_confidence() -> f64 {
    0.75
}

const fn default_true() -> bool {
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

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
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

const fn default_provider_timeout_ms() -> u64 {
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

#[derive(Clone)]
pub struct VoiceTriggersRepository {
    db: Database,
}

impl VoiceTriggersRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn get_settings(&self) -> AppResult<VoiceSettings> {
        self.db.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT enabled, language, recognition_mode, wake_word, \
                     wake_word_sensitivity, wake_word_timeout_seconds, stt_provider, stt_model, \
                     tts_enabled, tts_provider, tts_model, tts_voice, tts_speed, tts_volume, \
                     unrecognized_response_tts, wake_word_provider, wake_word_model, whisper_threads, \
                     vad_provider, activation_policy, tts_fallback_enabled, max_concurrent_sessions \
                     FROM voice_settings WHERE id = 1",
                    [],
                    |r| {
                        let mode_raw: String = r.get(2)?;
                        Ok(VoiceSettings {
                            enabled: r.get::<_, i64>(0)? != 0,
                            language: r.get(1)?,
                            recognition_mode: VoiceRecognitionMode::from_db(&mode_raw),
                            wake_word: r.get(3)?,
                            wake_word_sensitivity: r.get(4)?,
                            wake_word_timeout_seconds: u32::try_from(r.get::<_, i64>(5)?.max(1))
                                .unwrap_or(6),
                            stt_provider: r.get(6)?,
                            stt_model: r.get(7)?,
                            tts_enabled: r.get::<_, i64>(8)? != 0,
                            tts_provider: r.get(9)?,
                            tts_model: r.get(10)?,
                            tts_voice: r.get(11)?,
                            tts_speed: r.get(12)?,
                            tts_volume: u8::try_from(r.get::<_, i64>(13)?.clamp(0, 100))
                                .unwrap_or(80),
                            unrecognized_response_tts: r.get(14)?,
                            wake_word_provider: r.get(15)?,
                            wake_word_model: r.get(16)?,
                            whisper_threads: u8::try_from(r.get::<_, i64>(17)?.clamp(1, 8))
                                .unwrap_or(2),
                            vad_provider: r.get(18)?,
                            activation_policy: r.get(19)?,
                            tts_fallback_enabled: r.get::<_, i64>(20)? != 0,
                            max_concurrent_sessions: u8::try_from(r.get::<_, i64>(21)?.clamp(1, 32))
                                .unwrap_or(4),
                        })
                    },
                )
                .optional()?;
            Ok(row.unwrap_or_default())
        })
    }

    pub fn save_settings(&self, settings: &VoiceSettings) -> AppResult<VoiceSettings> {
        let now = Utc::now().to_rfc3339();
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO voice_settings ( \
                    id, enabled, language, recognition_mode, wake_word, wake_word_sensitivity, \
                    wake_word_timeout_seconds, stt_provider, stt_model, tts_enabled, tts_provider, \
                    tts_model, tts_voice, tts_speed, tts_volume, unrecognized_response_tts, \
                    wake_word_provider, wake_word_model, whisper_threads, vad_provider, \
                    activation_policy, tts_fallback_enabled, max_concurrent_sessions, updated_at \
                 ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23) \
                 ON CONFLICT(id) DO UPDATE SET \
                    enabled = excluded.enabled, \
                    language = excluded.language, \
                    recognition_mode = excluded.recognition_mode, \
                    wake_word = excluded.wake_word, \
                    wake_word_sensitivity = excluded.wake_word_sensitivity, \
                    wake_word_timeout_seconds = excluded.wake_word_timeout_seconds, \
                    stt_provider = excluded.stt_provider, \
                    stt_model = excluded.stt_model, \
                    tts_enabled = excluded.tts_enabled, \
                    tts_provider = excluded.tts_provider, \
                    tts_model = excluded.tts_model, \
                    tts_voice = excluded.tts_voice, \
                    tts_speed = excluded.tts_speed, \
                    tts_volume = excluded.tts_volume, \
                    unrecognized_response_tts = excluded.unrecognized_response_tts, \
                    wake_word_provider = excluded.wake_word_provider, \
                    wake_word_model = excluded.wake_word_model, \
                    whisper_threads = excluded.whisper_threads, \
                    vad_provider = excluded.vad_provider, \
                    activation_policy = excluded.activation_policy, \
                    tts_fallback_enabled = excluded.tts_fallback_enabled, \
                    max_concurrent_sessions = excluded.max_concurrent_sessions, \
                    updated_at = excluded.updated_at",
                params![
                    i64::from(settings.enabled),
                    settings.language,
                    settings.recognition_mode.as_str(),
                    settings.wake_word,
                    settings.wake_word_sensitivity,
                    i64::from(settings.wake_word_timeout_seconds),
                    settings.stt_provider,
                    settings.stt_model,
                    i64::from(settings.tts_enabled),
                    settings.tts_provider,
                    settings.tts_model,
                    settings.tts_voice,
                    settings.tts_speed,
                    i64::from(settings.tts_volume),
                    settings.unrecognized_response_tts,
                    settings.wake_word_provider,
                    settings.wake_word_model,
                    i64::from(settings.whisper_threads.clamp(1, 8)),
                    settings.vad_provider,
                    settings.activation_policy,
                    i64::from(settings.tts_fallback_enabled),
                    i64::from(settings.max_concurrent_sessions.clamp(1, 32)),
                    now,
                ],
            )?;
            Ok(())
        })?;
        self.get_settings()
    }

    pub fn list_triggers(&self) -> AppResult<Vec<VoiceTrigger>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, description, phrases_json, match_type, action, parameters_json, \
                 priority, cooldown_seconds, min_confidence, require_wake_word, permissions_json, \
                 response_tts, enabled, created_at, updated_at \
                 FROM voice_triggers ORDER BY priority DESC, name ASC",
            )?;
            let rows = stmt
                .query_map([], map_trigger_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
    }

    pub fn get_trigger(&self, id: &str) -> AppResult<Option<VoiceTrigger>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, name, description, phrases_json, match_type, action, parameters_json, \
                 priority, cooldown_seconds, min_confidence, require_wake_word, permissions_json, \
                 response_tts, enabled, created_at, updated_at \
                 FROM voice_triggers WHERE id = ?1",
                [id],
                map_trigger_row,
            )
            .optional()
        })
    }

    pub fn create_trigger(&self, input: &VoiceTriggerInput) -> AppResult<VoiceTrigger> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let phrases_json = serde_json::to_string(&input.phrases)
            .map_err(|err| AppError::internal(format!("Falha ao serializar frases: {err}")))?;
        let params_json = serde_json::to_string(&input.parameters)
            .map_err(|err| AppError::internal(format!("Falha ao serializar parâmetros: {err}")))?;
        let perms_json = serde_json::to_string(&input.permissions)
            .map_err(|err| AppError::internal(format!("Falha ao serializar permissões: {err}")))?;

        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO voice_triggers ( \
                    id, name, description, phrases_json, match_type, action, parameters_json, \
                    priority, cooldown_seconds, min_confidence, require_wake_word, permissions_json, \
                    response_tts, enabled, created_at, updated_at \
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    id,
                    input.name,
                    input.description,
                    phrases_json,
                    input.match_type.as_str(),
                    input.action,
                    params_json,
                    input.priority,
                    input.cooldown_seconds,
                    input.min_confidence,
                    i64::from(input.require_wake_word),
                    perms_json,
                    input.response_tts,
                    i64::from(input.enabled),
                    now,
                    now,
                ],
            )?;
            Ok(())
        })?;

        self.get_trigger(&id)?
            .ok_or_else(|| AppError::internal("Trigger criado não encontrado"))
    }

    pub fn update_trigger(
        &self,
        id: &str,
        input: &VoiceTriggerInput,
    ) -> AppResult<Option<VoiceTrigger>> {
        if self.get_trigger(id)?.is_none() {
            return Ok(None);
        }
        let now = Utc::now().to_rfc3339();
        let phrases_json = serde_json::to_string(&input.phrases)
            .map_err(|err| AppError::internal(format!("Falha ao serializar frases: {err}")))?;
        let params_json = serde_json::to_string(&input.parameters)
            .map_err(|err| AppError::internal(format!("Falha ao serializar parâmetros: {err}")))?;
        let perms_json = serde_json::to_string(&input.permissions)
            .map_err(|err| AppError::internal(format!("Falha ao serializar permissões: {err}")))?;

        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE voice_triggers SET \
                    name = ?1, description = ?2, phrases_json = ?3, match_type = ?4, \
                    action = ?5, parameters_json = ?6, priority = ?7, cooldown_seconds = ?8, \
                    min_confidence = ?9, require_wake_word = ?10, permissions_json = ?11, \
                    response_tts = ?12, enabled = ?13, updated_at = ?14 \
                 WHERE id = ?15",
                params![
                    input.name,
                    input.description,
                    phrases_json,
                    input.match_type.as_str(),
                    input.action,
                    params_json,
                    input.priority,
                    input.cooldown_seconds,
                    input.min_confidence,
                    i64::from(input.require_wake_word),
                    perms_json,
                    input.response_tts,
                    i64::from(input.enabled),
                    now,
                    id,
                ],
            )?;
            Ok(())
        })?;

        self.get_trigger(id)
    }

    pub fn set_trigger_enabled(&self, id: &str, enabled: bool) -> AppResult<Option<VoiceTrigger>> {
        let now = Utc::now().to_rfc3339();
        let changed = self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE voice_triggers SET enabled = ?1, updated_at = ?2 WHERE id = ?3",
                params![i64::from(enabled), now, id],
            )
        })?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_trigger(id)
    }

    pub fn duplicate_trigger(&self, id: &str) -> AppResult<Option<VoiceTrigger>> {
        let Some(existing) = self.get_trigger(id)? else {
            return Ok(None);
        };
        let suffix = " (cópia)";
        let max_base = 100usize.saturating_sub(suffix.len());
        let base_name: String = existing.name.chars().take(max_base).collect();
        let copy_input = VoiceTriggerInput {
            name: format!("{base_name}{suffix}"),
            description: existing.description,
            phrases: existing.phrases,
            match_type: existing.match_type,
            action: existing.action,
            parameters: existing.parameters,
            priority: existing.priority,
            cooldown_seconds: existing.cooldown_seconds,
            min_confidence: existing.min_confidence,
            require_wake_word: existing.require_wake_word,
            permissions: existing.permissions,
            response_tts: existing.response_tts,
            enabled: false,
        };
        self.create_trigger(&copy_input).map(Some)
    }

    pub fn delete_trigger(&self, id: &str) -> AppResult<bool> {
        let deleted = self
            .db
            .with_conn(|conn| conn.execute("DELETE FROM voice_triggers WHERE id = ?1", [id]))?;
        Ok(deleted > 0)
    }

    pub fn record_history(&self, entry: &NewVoiceHistoryEntry) -> AppResult<VoiceHistoryEntry> {
        let history_repo =
            crate::infrastructure::repositories::history::HistoryRepository::new(self.db.clone());
        let status = match entry.status {
            VoiceHistoryStatus::Simulated => crate::domain::history::HistoryStatus::Simulated,
            VoiceHistoryStatus::Completed => crate::domain::history::HistoryStatus::Completed,
            VoiceHistoryStatus::Error => crate::domain::history::HistoryStatus::Error,
            VoiceHistoryStatus::Ignored => crate::domain::history::HistoryStatus::Ignored,
        };
        let is_sim = entry.status == VoiceHistoryStatus::Simulated;
        let settings = self.get_settings().ok();
        let stt_provider = settings.as_ref().map(|s| s.stt_provider.clone());
        let stt_model = settings.as_ref().map(|s| s.stt_model.clone());

        let id = history_repo.record(&crate::domain::history::NewHistoryEntry {
            category: crate::domain::history::HistoryCategory::Voice,
            action: entry
                .action
                .clone()
                .unwrap_or_else(|| "voice.unmatched".to_owned()),
            status,
            title: entry.trigger_name.clone(),
            resource_id: entry.trigger_id.clone(),
            queue_item_id: None,
            correlation_id: None,
            requested_by: if is_sim {
                "voice-simulator".to_owned()
            } else {
                "voice".to_owned()
            },
            requested_name: Some(if is_sim {
                "Simulador de voz".to_owned()
            } else {
                "Voice Trigger".to_owned()
            }),
            source: if is_sim {
                crate::domain::history::HistorySource::Web
            } else {
                crate::domain::history::HistorySource::Voice
            },
            channel_id: None,
            provider: stt_provider.clone(),
            error_message: entry.error.clone(),
            metadata: crate::domain::history::HistoryMetadata::Voice {
                trigger_id: entry.trigger_id.clone(),
                phrase_matched: entry.phrase_matched.clone(),
                spoken_text: entry.spoken_text.clone(),
                confidence: entry.confidence,
                latency_ms: entry.latency_ms,
                stt_provider,
                stt_model,
            },
        })?;
        Ok(VoiceHistoryEntry {
            id,
            trigger_id: entry.trigger_id.clone(),
            trigger_name: entry.trigger_name.clone(),
            phrase_matched: entry.phrase_matched.clone(),
            spoken_text: entry.spoken_text.clone(),
            action: entry.action.clone(),
            status: entry.status,
            confidence: entry.confidence,
            latency_ms: entry.latency_ms,
            executed_at: crate::domain::history::now_utc_iso_ms(),
            error: entry.error.clone(),
        })
    }

    pub fn list_history(
        &self,
        pagination: Pagination,
    ) -> AppResult<PaginatedResponse<VoiceHistoryEntry>> {
        let history_repo =
            crate::infrastructure::repositories::history::HistoryRepository::new(self.db.clone());
        let page = history_repo.paginate(
            pagination,
            &crate::domain::history::HistoryFilter {
                category: Some(crate::domain::history::HistoryCategory::Voice),
                ..Default::default()
            },
        )?;
        let data = page
            .data
            .into_iter()
            .map(|e| VoiceHistoryEntry {
                id: e.id,
                trigger_id: e
                    .metadata
                    .get("trigger_id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .or(e.resource_id),
                trigger_name: e.title,
                phrase_matched: e
                    .metadata
                    .get("phrase_matched")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                spoken_text: e
                    .metadata
                    .get("spoken_text")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                action: (e.action != "voice.unmatched").then_some(e.action),
                status: VoiceHistoryStatus::from_db(&e.status),
                confidence: e
                    .metadata
                    .get("confidence")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                latency_ms: e
                    .metadata
                    .get("latency_ms")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                executed_at: e.created_at,
                error: e.error_message,
            })
            .collect();
        Ok(PaginatedResponse {
            data,
            meta: page.meta,
        })
    }

    pub fn last_recognized_at(&self) -> AppResult<Option<String>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT created_at FROM history \
                 WHERE category = 'voice' AND status IN ('completed', 'simulated') \
                 ORDER BY created_at DESC, id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()
        })
    }

    pub fn get_provider_config(
        &self,
        category: &str,
        provider_id: &str,
    ) -> AppResult<Option<StoredProviderConfig>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT category, provider_id, enabled, config_json, updated_at \
                 FROM voice_provider_configs WHERE category = ?1 AND provider_id = ?2",
                params![category, provider_id],
                |r| {
                    let config_json: String = r.get(3)?;
                    let data: StoredProviderConfigData =
                        serde_json::from_str(&config_json).unwrap_or_default();
                    Ok(StoredProviderConfig {
                        category: r.get(0)?,
                        provider_id: r.get(1)?,
                        enabled: r.get::<_, i64>(2)? != 0,
                        data,
                        updated_at: r.get(4)?,
                    })
                },
            )
            .optional()
        })
    }

    pub fn save_provider_config(
        &self,
        category: &str,
        provider_id: &str,
        enabled: bool,
        data: &StoredProviderConfigData,
    ) -> AppResult<StoredProviderConfig> {
        let now = Utc::now().to_rfc3339();
        let config_json = serde_json::to_string(data)
            .map_err(|err| AppError::internal(format!("Falha ao serializar config: {err}")))?;
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO voice_provider_configs (category, provider_id, enabled, config_json, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(category, provider_id) DO UPDATE SET \
                    enabled = excluded.enabled, \
                    config_json = excluded.config_json, \
                    updated_at = excluded.updated_at",
                params![category, provider_id, i64::from(enabled), config_json, now],
            )?;
            Ok(())
        })?;
        Ok(StoredProviderConfig {
            category: category.to_owned(),
            provider_id: provider_id.to_owned(),
            enabled,
            data: data.clone(),
            updated_at: now,
        })
    }
}

fn map_trigger_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<VoiceTrigger> {
    let phrases_json: String = r.get(3)?;
    let match_type_raw: String = r.get(4)?;
    let params_json: String = r.get(6)?;
    let perms_json: String = r.get(11)?;

    let phrases: Vec<String> = serde_json::from_str(&phrases_json).unwrap_or_default();
    let parameters: VoiceActionParameters = serde_json::from_str(&params_json).unwrap_or_default();
    let permissions: Vec<String> = serde_json::from_str(&perms_json).unwrap_or_default();

    Ok(VoiceTrigger {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        phrases,
        match_type: VoiceMatchType::from_db(&match_type_raw),
        action: r.get(5)?,
        parameters,
        priority: r.get(7)?,
        cooldown_seconds: r.get(8)?,
        min_confidence: r.get(9)?,
        require_wake_word: r.get::<_, i64>(10)? != 0,
        permissions,
        response_tts: r.get(12)?,
        enabled: r.get::<_, i64>(13)? != 0,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
    })
}
