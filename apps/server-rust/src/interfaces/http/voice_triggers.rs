use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use base64::Engine as _;

use crate::app::AppState;
use crate::domain::voice::actions::{ActionDispatcher, ActionRegistry};
use crate::domain::voice::engine::{
    ActivationPolicy, MAX_VOICE_AUDIO_UPLOAD_BYTES, ManagedModelRecord, ModelStorageSummary,
    ProviderCategory, ProviderHealth, TtsProvider, VoiceSessionSnapshot,
    parse_wav_to_canonical_16k_mono,
};
use crate::domain::voice::models::{
    InstallExternalVoiceModelRequest, MAX_KWS_MODEL_BYTES, VoiceModelDownloadProgress,
    VoiceModelInfo, cancel_model_download, import_kws_model_bytes, list_voice_models_with_runtime,
    remove_installed_model_checked, start_catalog_model_install, start_external_model_install,
};
use crate::domain::voice::ports::VoiceProvider;
use crate::domain::voice::service::{VoiceRecognitionStatus, VoiceSimulationResult};
use crate::domain::voice::streamforge_adapter::play_tts_wav_to_teamspeak;
use crate::domain::voice::templates::{
    ActionTemplateSpec, all_action_template_specs, example_context_for_action, render_safe_template,
};
use crate::domain::voice::tts_commercial::{
    CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind, validate_remote_tts_endpoint,
};
use crate::infrastructure::repositories::voice_triggers::{
    StoredProviderConfigData, VoiceHistoryEntry, VoiceSettings, VoiceTrigger, VoiceTriggerInput,
};
use crate::interfaces::http::auth::OkResponse;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SimulateVoiceRequest {
    pub text: String,
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstallVoiceModelRequest {
    pub model_id: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CancelVoiceModelRequest {
    pub provider: String,
    pub id: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportKwsModelRequest {
    pub filename: String,
    pub data_base64: String,
    pub wake_word: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SwitchVoiceModelRequest {
    pub category: ProviderCategory,
    pub model_id: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreviewTtsTemplateRequest {
    pub action: String,
    pub template: String,
    #[serde(default)]
    pub speak: bool,
}

#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreviewTtsTemplateResponse {
    pub diagnostic: Option<crate::domain::voice::engine::VoiceError>,
    pub fallback_provider: Option<String>,
    pub rendered_text: String,
    pub spoken: bool,
    pub message: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneTtsRequest {
    pub text: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
}

#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneTtsResponse {
    pub provider: String,
    pub fallback_used: bool,
    pub diagnostic: Option<crate::domain::voice::engine::VoiceError>,
    pub latency_ms: i64,
    pub audio_base64: String,
    pub mime_type: String,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneSttRequest {
    pub audio_base64: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneSttResponse {
    pub provider: String,
    pub model: String,
    pub text: String,
    pub confidence: Option<f64>,
    pub latency_ms: i64,
    pub input_sample_rate_hz: u32,
    pub duration_ms: u64,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneKwsTestRequest {
    pub audio_base64: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub wake_word: Option<String>,
    #[serde(default)]
    pub sensitivity: Option<f64>,
    #[serde(default)]
    pub activation_policy: Option<String>,
}

#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StandaloneKwsTestResponse {
    pub detected: bool,
    pub provider_id: String,
    pub wake_word: String,
    pub score: Option<f64>,
    pub latency_ms: i64,
    pub trailing_command_text: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceProviderConfigResponse {
    pub category: String,
    pub provider_id: String,
    pub enabled: bool,
    pub endpoint_url: String,
    pub region: Option<String>,
    pub voice_id: Option<String>,
    pub timeout_ms: u64,
    pub has_api_key: bool,
    pub updated_at: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateVoiceProviderConfigRequest {
    pub enabled: bool,
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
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

#[derive(Debug, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum UpdateVoiceTriggerBody {
    Full(Box<VoiceTriggerInput>),
    Toggle { enabled: bool },
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/voice-triggers/settings",
            get(get_voice_settings).patch(patch_voice_settings),
        )
        .route("/api/voice-triggers/status", get(get_voice_status))
        .route("/api/voice-triggers/providers", get(get_voice_providers))
        .route(
            "/api/voice-triggers/engine/providers",
            get(get_voice_engine_providers),
        )
        .route(
            "/api/voice-triggers/engine/providers/{category}/{provider_id}/config",
            get(get_voice_provider_config).put(update_voice_provider_config),
        )
        .route(
            "/api/voice-triggers/engine/sessions",
            get(get_voice_engine_sessions),
        )
        .route(
            "/api/voice-triggers/engine/tts/synthesize",
            post(synthesize_standalone_tts),
        )
        .route(
            "/api/voice-triggers/engine/stt/transcribe",
            post(transcribe_standalone_stt),
        )
        .route(
            "/api/voice-triggers/engine/kws/test",
            post(test_standalone_kws),
        )
        .route("/api/voice-triggers/templates", get(list_action_templates))
        .route(
            "/api/voice-triggers/tts/preview",
            post(preview_tts_template),
        )
        .route("/api/voice-triggers/models", get(list_models))
        .route("/api/voice-triggers/models/install", post(install_model))
        .route(
            "/api/voice-triggers/models/install-external",
            post(install_external_model),
        )
        .route(
            "/api/voice-triggers/models/import-kws",
            post(import_kws_model).layer(axum::extract::DefaultBodyLimit::max(
                (MAX_KWS_MODEL_BYTES * 4) / 3 + 4096,
            )),
        )
        .route(
            "/api/voice-triggers/engine/models/summary",
            get(get_model_storage_summary),
        )
        .route(
            "/api/voice-triggers/engine/models/switch",
            post(switch_active_voice_model),
        )
        .route("/api/voice-triggers/models/cancel", post(cancel_model))
        .route(
            "/api/voice-triggers/models/{provider}/{id}",
            get(preview_kws_sample).delete(delete_model),
        )
        .route("/api/voice-triggers/simulate", post(simulate_voice_trigger))
        .route("/api/voice-triggers/history", get(list_voice_history))
        .route(
            "/api/voice-triggers",
            get(list_voice_triggers).post(create_voice_trigger),
        )
        .route(
            "/api/voice-triggers/{id}",
            axum::routing::patch(update_voice_trigger).delete(delete_voice_trigger),
        )
        .route(
            "/api/voice-triggers/{id}/duplicate",
            post(duplicate_voice_trigger),
        )
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/settings",
    responses((status = 200, body = VoiceSettings))
)]
pub async fn get_voice_settings(State(state): State<AppState>) -> AppResult<Json<VoiceSettings>> {
    Ok(Json(state.voice.repo().get_settings()?))
}

#[utoipa::path(
    patch,
    path = "/api/voice-triggers/settings",
    request_body = VoiceSettings,
    responses(
        (status = 200, body = VoiceSettings),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn patch_voice_settings(
    State(state): State<AppState>,
    Json(mut settings): Json<VoiceSettings>,
) -> AppResult<Json<VoiceSettings>> {
    validate_voice_settings(&state, &mut settings)?;
    let previous = state.voice.repo().get_settings().ok();
    if settings.enabled
        && previous.as_ref().is_some_and(|prev| {
            prev.wake_word_provider != settings.wake_word_provider
                || prev.wake_word_model != settings.wake_word_model
        })
    {
        let voice = state.voice.clone();
        let provider = settings.wake_word_provider.clone();
        let model = settings.wake_word_model.clone();
        tokio::task::spawn_blocking(move || voice.activate_kws_model(&provider, &model))
            .await
            .map_err(|error| voice_worker_error("kws", &error))??;
    }
    let saved = state.voice.repo().save_settings(&settings)?;
    state.voice.apply_settings_live(&saved);
    if let Some(prev) = previous
        && (prev.stt_provider != saved.stt_provider || prev.stt_model != saved.stt_model)
    {
        state
            .voice
            .on_model_uninstalled(ProviderCategory::Stt, &prev.stt_model);
    }
    if let Ok(val) = serde_json::to_value(&saved) {
        state.broadcast("voice_triggers.settings.updated", val);
    }
    if let Ok(status) = state.voice.status(state.teamspeak.status().connected)
        && let Ok(val) = serde_json::to_value(&status)
    {
        state.broadcast("voice_triggers.status.updated", val);
    }
    Ok(Json(saved))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/status",
    responses((status = 200, body = VoiceRecognitionStatus))
)]
pub async fn get_voice_status(
    State(state): State<AppState>,
) -> AppResult<Json<VoiceRecognitionStatus>> {
    let ts_connected = state.teamspeak.status().connected;
    Ok(Json(state.voice.status(ts_connected)?))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/providers",
    responses((status = 200, body = Vec<VoiceProvider>))
)]
pub async fn get_voice_providers(State(state): State<AppState>) -> Json<Vec<VoiceProvider>> {
    Json(state.voice.providers())
}

#[derive(serde::Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceProviderDiagnosticHealth {
    #[serde(flatten)]
    pub health: ProviderHealth,
    pub diagnostic: Option<crate::domain::voice::engine::VoiceError>,
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/engine/providers",
    responses((status = 200, body = Vec<VoiceProviderDiagnosticHealth>))
)]
pub async fn get_voice_engine_providers(
    State(state): State<AppState>,
) -> Json<Vec<VoiceProviderDiagnosticHealth>> {
    let mut list = state.voice.refresh_provider_health();
    for kind in [
        CommercialTtsKind::ElevenLabs,
        CommercialTtsKind::AzureSpeech,
        CommercialTtsKind::AmazonPolly,
        CommercialTtsKind::CustomRemote,
    ] {
        let adapter = match state
            .voice
            .repo()
            .get_provider_config("tts", kind.id())
            .ok()
            .flatten()
        {
            Some(stored) => CommercialTtsAdapter::new(
                kind,
                CommercialTtsConfig {
                    enabled: stored.enabled,
                    endpoint_url: stored.data.endpoint_url,
                    api_key: stored.data.api_key,
                    region: stored.data.region,
                    voice_id: stored.data.voice_id,
                    timeout_ms: stored.data.timeout_ms,
                },
            ),
            None => CommercialTtsAdapter::disabled(kind),
        };
        let health = adapter.health();

        if !list.iter().any(|existing| {
            existing.category == health.category && existing.provider_id == health.provider_id
        }) {
            list.push(health);
        }
    }
    Json(
        list.into_iter()
            .map(|mut health| {
                let diagnostic = health.last_error.as_ref().map(|error| {
                    crate::domain::voice::engine::VoiceError::recoverable(
                        &health.provider_id,
                        error,
                    )
                    .context(
                        match health.category {
                            ProviderCategory::Vad => "vad",
                            ProviderCategory::Kws => "kws",
                            ProviderCategory::Stt => "stt",
                            ProviderCategory::Tts => "tts",
                        },
                        None,
                        None,
                    )
                });
                health.last_error = diagnostic.as_ref().map(|error| error.message.clone());
                health.detail = health
                    .detail
                    .map(|detail| crate::domain::voice::engine::errors::sanitize(&detail, &[]));
                VoiceProviderDiagnosticHealth { health, diagnostic }
            })
            .collect(),
    )
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/engine/providers/{category}/{provider_id}/config",
    params(
        ("category" = String, Path, description = "Voice engine provider category (vad | kws | stt | tts)"),
        ("provider_id" = String, Path, description = "Voice engine provider identifier")
    ),
    responses(
        (status = 200, body = VoiceProviderConfigResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn get_voice_provider_config(
    State(state): State<AppState>,
    Path((category, provider_id)): Path<(String, String)>,
) -> AppResult<Json<VoiceProviderConfigResponse>> {
    let cat = category.trim().to_ascii_lowercase();
    if !matches!(cat.as_str(), "vad" | "kws" | "stt" | "tts") {
        return Err(AppError::bad_request(format!(
            "Categoria de provider inválida: '{category}'"
        )));
    }
    let default_endpoint = CommercialTtsKind::from_id(&provider_id)
        .map_or_default(|k| k.default_endpoint().to_owned());

    let stored = state.voice.repo().get_provider_config(&cat, &provider_id)?;
    let resp = match stored {
        Some(s) => VoiceProviderConfigResponse {
            category: s.category,
            provider_id: s.provider_id,
            enabled: s.enabled,
            endpoint_url: if s.data.endpoint_url.trim().is_empty() {
                default_endpoint
            } else {
                s.data.endpoint_url
            },
            region: s.data.region,
            voice_id: s.data.voice_id,
            timeout_ms: s.data.timeout_ms,
            has_api_key: s
                .data
                .api_key
                .as_deref()
                .is_some_and(|k| !k.trim().is_empty()),
            updated_at: Some(s.updated_at),
        },
        None => VoiceProviderConfigResponse {
            category: cat,
            provider_id,
            enabled: false,
            endpoint_url: default_endpoint,
            region: None,
            voice_id: None,
            timeout_ms: default_provider_timeout_ms(),
            has_api_key: false,
            updated_at: None,
        },
    };
    Ok(Json(resp))
}

#[utoipa::path(
    put,
    path = "/api/voice-triggers/engine/providers/{category}/{provider_id}/config",
    params(
        ("category" = String, Path, description = "Voice engine provider category (vad | kws | stt | tts)"),
        ("provider_id" = String, Path, description = "Voice engine provider identifier")
    ),
    request_body = UpdateVoiceProviderConfigRequest,
    responses(
        (status = 200, body = VoiceProviderConfigResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn update_voice_provider_config(
    State(state): State<AppState>,
    Path((category, provider_id)): Path<(String, String)>,
    Json(body): Json<UpdateVoiceProviderConfigRequest>,
) -> AppResult<Json<VoiceProviderConfigResponse>> {
    let cat = category.trim().to_ascii_lowercase();
    if !matches!(cat.as_str(), "vad" | "kws" | "stt" | "tts") {
        return Err(AppError::bad_request(format!(
            "Categoria de provider inválida: '{category}'"
        )));
    }
    let existing = state.voice.repo().get_provider_config(&cat, &provider_id)?;
    let next_api_key = if body.clear_api_key {
        None
    } else if let Some(key) = body.api_key.filter(|k| !k.trim().is_empty()) {
        Some(key.trim().to_owned())
    } else {
        existing.and_then(|e| e.data.api_key)
    };

    let endpoint_url = if body.endpoint_url.trim().is_empty() {
        CommercialTtsKind::from_id(&provider_id).map_or_default(|k| k.default_endpoint().to_owned())
    } else {
        body.endpoint_url.trim().to_owned()
    };

    if let Some(kind) = CommercialTtsKind::from_id(&provider_id)
        && body.enabled
    {
        validate_remote_tts_endpoint(&endpoint_url).map_err(AppError::bad_request)?;
        if kind != CommercialTtsKind::CustomRemote && next_api_key.is_none() {
            return Err(AppError::bad_request(format!(
                "Informe a API Key / Credencial para ativar '{}'",
                kind.display_name()
            )));
        }
        if kind == CommercialTtsKind::AmazonPolly {
            crate::domain::voice::tts_commercial::validate_polly_credentials(
                next_api_key.as_deref().unwrap_or(""),
            )
            .map_err(AppError::bad_request)?;
        }
    }

    let data = StoredProviderConfigData {
        endpoint_url,
        api_key: next_api_key,
        region: body
            .region
            .map(|r| r.trim().to_owned())
            .filter(|r| !r.is_empty()),
        voice_id: body
            .voice_id
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty()),
        timeout_ms: body.timeout_ms.clamp(1_000, 60_000),
    };
    let saved = state
        .voice
        .repo()
        .save_provider_config(&cat, &provider_id, body.enabled, &data)?;
    if cat == "tts" {
        state.voice.sync_commercial_tts_providers();
    }
    state.broadcast(
        "voice_engine.providers.updated",
        json!({ "category": saved.category, "providerId": saved.provider_id }),
    );

    Ok(Json(VoiceProviderConfigResponse {
        category: saved.category,
        provider_id: saved.provider_id,
        enabled: saved.enabled,
        endpoint_url: saved.data.endpoint_url,
        region: saved.data.region,
        voice_id: saved.data.voice_id,
        timeout_ms: saved.data.timeout_ms,
        has_api_key: saved
            .data
            .api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty()),
        updated_at: Some(saved.updated_at),
    }))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/engine/sessions",
    responses((status = 200, body = Vec<VoiceSessionSnapshot>))
)]
pub async fn get_voice_engine_sessions(
    State(state): State<AppState>,
) -> Json<Vec<VoiceSessionSnapshot>> {
    Json(state.voice.active_sessions())
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/engine/tts/synthesize",
    request_body = StandaloneTtsRequest,
    responses(
        (status = 200, body = StandaloneTtsResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn synthesize_standalone_tts(
    State(state): State<AppState>,
    Json(body): Json<StandaloneTtsRequest>,
) -> AppResult<Json<StandaloneTtsResponse>> {
    let text = body.text.trim();
    if text.is_empty() || text.len() > 500 {
        return Err(AppError::bad_request(
            "Texto TTS deve ter entre 1 e 500 caracteres",
        ));
    }
    let mut settings = state.voice.repo().get_settings()?;
    settings.tts_enabled = true;
    if let Some(p) = body.provider.filter(|s| !s.trim().is_empty()) {
        settings.tts_provider = p;
    }
    if let Some(m) = body.model.filter(|s| !s.trim().is_empty()) {
        settings.tts_model = m;
    }
    if let Some(v) = body.voice.filter(|s| !s.trim().is_empty()) {
        settings.tts_voice = v;
    }
    if let Some(s) = body.speed {
        settings.tts_speed = s.clamp(0.25, 4.0);
    }

    let text_owned = text.to_owned();
    let voice_svc = state.voice.clone();
    let (res, provider_used, diagnostic) = tokio::task::spawn_blocking(move || {
        voice_svc.synthesize_tts_report(&text_owned, &settings)
    })
    .await
    .map_err(|err| voice_worker_error("tts", &err))??;

    let bytes = std::fs::read(&res.wav_path)
        .map_err(|err| AppError::internal(format!("Falha ao ler WAV sintetizado: {err}")))?;
    let audio_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Json(StandaloneTtsResponse {
        provider: provider_used,
        fallback_used: diagnostic.is_some(),
        diagnostic,
        latency_ms: res.latency_ms,
        audio_base64,
        mime_type: "audio/wav".to_owned(),
    }))
}

fn decode_base64_wav(audio_base64: &str) -> AppResult<(Vec<i16>, u32, u64)> {
    // Base64 expands bytes by 4/3; cap encoded string length before allocating.
    let max_b64_len = (MAX_VOICE_AUDIO_UPLOAD_BYTES * 4) / 3 + 64;
    let trimmed = audio_base64.trim();
    if trimmed.is_empty() {
        return Err(AppError::bad_request("Áudio WAV em base64 é obrigatório"));
    }
    if trimmed.len() > max_b64_len {
        return Err(AppError::bad_request(
            "Arquivo de áudio excede o limite de 10 MiB",
        ));
    }
    let cleaned = trimmed
        .split_once(',')
        .map_or(trimmed, |(_, payload)| payload);
    let raw = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .map_err(|err| AppError::bad_request(format!("Base64 de áudio inválido: {err}")))?;
    let (pcm_16k, input_fmt) =
        parse_wav_to_canonical_16k_mono(&raw).map_err(|err| AppError::bad_request(err.message))?;
    let duration_ms = (pcm_16k.len() as u64 * 1000) / 16_000;
    Ok((pcm_16k, input_fmt.sample_rate_hz, duration_ms))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/engine/stt/transcribe",
    request_body = StandaloneSttRequest,
    responses(
        (status = 200, body = StandaloneSttResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn transcribe_standalone_stt(
    State(state): State<AppState>,
    Json(body): Json<StandaloneSttRequest>,
) -> AppResult<Json<StandaloneSttResponse>> {
    let (pcm_16k, input_sample_rate_hz, duration_ms) = decode_base64_wav(&body.audio_base64)?;
    let settings = state.voice.repo().get_settings()?;
    let provider = body
        .provider
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| settings.stt_provider.clone());
    let model = body
        .model
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| settings.stt_model.clone());
    let language = body
        .language
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| settings.language.clone());
    let threads = settings.whisper_threads;

    let voice_svc = state.voice.clone();
    let provider_clone = provider.clone();
    let model_clone = model.clone();
    let hyp = tokio::task::spawn_blocking(move || {
        voice_svc.transcribe_pcm_standalone(
            &pcm_16k,
            &provider_clone,
            &model_clone,
            &language,
            threads,
        )
    })
    .await
    .map_err(|err| voice_worker_error("stt", &err))??;

    let confidence = if provider.eq_ignore_ascii_case("whisper") || hyp.confidence <= 0.0 {
        None
    } else {
        Some(hyp.confidence)
    };

    Ok(Json(StandaloneSttResponse {
        provider,
        model,
        text: hyp.text,
        confidence,
        latency_ms: hyp.latency_ms,
        input_sample_rate_hz,
        duration_ms,
    }))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/engine/kws/test",
    request_body = StandaloneKwsTestRequest,
    responses(
        (status = 200, body = StandaloneKwsTestResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn test_standalone_kws(
    State(state): State<AppState>,
    Json(body): Json<StandaloneKwsTestRequest>,
) -> AppResult<Json<StandaloneKwsTestResponse>> {
    let (pcm_16k, _, duration_ms) = decode_base64_wav(&body.audio_base64)?;
    let settings = state.voice.repo().get_settings()?;
    let provider_id = body
        .provider
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if settings.wake_word_provider == "vosk" {
                "vosk_kws".to_owned()
            } else {
                settings.wake_word_provider.clone()
            }
        });
    let wake_word = body
        .wake_word
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| settings.wake_word.clone());
    let sensitivity = body
        .sensitivity
        .unwrap_or(settings.wake_word_sensitivity)
        .clamp(0.0, 1.0);
    let policy_str = body
        .activation_policy
        .unwrap_or_else(|| settings.activation_policy.clone());
    let policy = if policy_str == "single_phrase" {
        ActivationPolicy::SinglePhrase
    } else {
        ActivationPolicy::Isolated
    };

    let detector = state
        .voice
        .provider_registry()
        .get_kws(&provider_id)
        .ok_or_else(|| {
            AppError::bad_request(format!("Provider KWS '{provider_id}' não encontrado"))
        })?;

    let detection = tokio::task::spawn_blocking(move || {
        detector.detect(&pcm_16k, &wake_word, sensitivity, policy)
    })
    .await
    .map_err(|err| voice_worker_error("kws", &err))?
    .map_err(|err| AppError::from(err.context("kws", None, None)))?;

    Ok(Json(StandaloneKwsTestResponse {
        detected: detection.detected,
        provider_id: detection.provider_id,
        wake_word: detection.wake_word,
        score: detection.score,
        latency_ms: detection.latency_ms,
        trailing_command_text: detection.trailing_command_text,
        duration_ms,
    }))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/templates",
    responses((status = 200, body = Vec<ActionTemplateSpec>))
)]
pub async fn list_action_templates() -> Json<Vec<ActionTemplateSpec>> {
    Json(all_action_template_specs())
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/tts/preview",
    request_body = PreviewTtsTemplateRequest,
    responses(
        (status = 200, body = PreviewTtsTemplateResponse),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn preview_tts_template(
    State(state): State<AppState>,
    Json(body): Json<PreviewTtsTemplateRequest>,
) -> AppResult<Json<PreviewTtsTemplateResponse>> {
    if !ActionRegistry::is_supported(&body.action) {
        return Err(AppError::bad_request(format!(
            "Ação '{}' não suportada",
            body.action
        )));
    }
    if body.template.len() > 500 {
        return Err(AppError::bad_request("Template TTS excede 500 caracteres"));
    }

    let ctx = example_context_for_action(&body.action);
    let rendered_text = render_safe_template(&body.template, &body.action, &ctx);
    if rendered_text.is_empty() {
        return Ok(Json(PreviewTtsTemplateResponse {
            rendered_text,
            diagnostic: None,
            fallback_provider: None,
            spoken: false,
            message: "Template vazio: nenhuma confirmação falada será emitida.".to_owned(),
        }));
    }

    if !body.speak {
        return Ok(Json(PreviewTtsTemplateResponse {
            rendered_text,
            diagnostic: None,
            fallback_provider: None,
            spoken: false,
            message: "Prévia renderizada sem executar a ação.".to_owned(),
        }));
    }

    let settings = state.voice.repo().get_settings()?;
    let voice_svc = state.voice.clone();
    let text_for_tts = rendered_text.clone();
    let settings_for_tts = settings.clone();
    let (synth, provider_used, diagnostic) = tokio::task::spawn_blocking(move || {
        voice_svc.synthesize_tts_report(&text_for_tts, &settings_for_tts)
    })
    .await
    .map_err(|err| voice_worker_error("tts", &err))??;

    let fallback_provider = diagnostic.as_ref().map(|_| provider_used);
    let wav_path = synth.wav_path;
    if state.teamspeak.status().connected {
        let play_res = play_tts_wav_to_teamspeak(&state, &wav_path, settings.tts_volume).await;
        let _ = std::fs::remove_file(&wav_path);
        play_res?;
        return Ok(Json(PreviewTtsTemplateResponse {
            rendered_text,
            diagnostic,
            fallback_provider,
            spoken: true,
            message: format!(
                "Resposta TTS reproduzida no TeamSpeak sem executar a ação ({} ms).",
                synth.latency_ms
            ),
        }));
    }
    let _ = std::fs::remove_file(&wav_path);

    Ok(Json(PreviewTtsTemplateResponse {
        rendered_text,
        diagnostic,
        fallback_provider,
        spoken: false,
        message: format!(
            "Áudio TTS sintetizado ({} ms). Conecte o bot ao TeamSpeak para ouvir no canal.",
            synth.latency_ms
        ),
    }))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/models",
    responses((status = 200, body = Vec<VoiceModelInfo>))
)]
pub async fn list_models(State(state): State<AppState>) -> AppResult<Json<Vec<VoiceModelInfo>>> {
    let settings = state.voice.repo().get_settings()?;
    let models = tokio::task::spawn_blocking(move || {
        list_voice_models_with_runtime(
            &state.env.storage.data_root,
            &settings,
            state.voice.whisper(),
        )
    })
    .await
    .map_err(|_| AppError::bad_request("Falha ao consultar modelos"))?;
    Ok(Json(models))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/models/cancel",
    request_body = CancelVoiceModelRequest,
    responses((status = 200, body = OkResponse))
)]
pub async fn cancel_model(
    State(state): State<AppState>,
    Json(body): Json<CancelVoiceModelRequest>,
) -> Json<OkResponse> {
    let _ = cancel_model_download(&state, &body.provider, &body.id);
    Json(OkResponse { ok: true })
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/models/install",
    request_body = InstallVoiceModelRequest,
    responses(
        (status = 200, body = VoiceModelDownloadProgress),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn install_model(
    State(state): State<AppState>,
    Json(body): Json<InstallVoiceModelRequest>,
) -> AppResult<Json<VoiceModelDownloadProgress>> {
    let progress = start_catalog_model_install(state, &body.model_id)?;
    Ok(Json(progress))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/models/install-external",
    request_body = InstallExternalVoiceModelRequest,
    responses(
        (status = 200, body = VoiceModelDownloadProgress),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn install_external_model(
    State(state): State<AppState>,
    Json(body): Json<InstallExternalVoiceModelRequest>,
) -> AppResult<Json<VoiceModelDownloadProgress>> {
    let progress = start_external_model_install(state, &body)?;
    Ok(Json(progress))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/models/import-kws",
    request_body = ImportKwsModelRequest,
    responses(
        (status = 200, body = VoiceModelInfo),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn import_kws_model(
    State(state): State<AppState>,
    Json(body): Json<ImportKwsModelRequest>,
) -> AppResult<Json<VoiceModelInfo>> {
    let max_b64 = (MAX_KWS_MODEL_BYTES * 4) / 3 + 64;
    let trimmed = body.data_base64.trim();
    if trimmed.is_empty() || trimmed.len() > max_b64 {
        return Err(AppError::bad_request(
            "Conteúdo base64 do modelo KWS inválido ou acima de 10 MiB",
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .map_err(|err| AppError::bad_request(format!("Base64 inválido: {err}")))?;
    let filename = if let Some(word) = body.wake_word {
        let normalized = crate::domain::voice::trigger_engine::normalize_text(&word);
        if normalized.is_empty()
            || normalized.len() > 80
            || !normalized
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == ' ')
        {
            return Err(AppError::bad_request(
                "Informe uma palavra de ativação válida com até 80 caracteres",
            ));
        }
        format!(
            "{}__{}.wav",
            normalized.replace(' ', "_"),
            uuid::Uuid::new_v4().simple()
        )
    } else {
        body.filename
    };
    let root = state.env.storage.data_root.clone();
    let info =
        tokio::task::spawn_blocking(move || import_kws_model_bytes(&root, &filename, &bytes))
            .await
            .map_err(|_| AppError::bad_request("Falha ao processar amostra KWS"))??;
    let voice = state.voice.clone();
    tokio::task::spawn_blocking(move || voice.reload_kws_templates())
        .await
        .map_err(|_| AppError::bad_request("Amostra salva, mas houve falha ao recarregar KWS"))?;
    state.broadcast(
        "voice_triggers.models.updated",
        json!({ "provider": info.provider, "id": info.id }),
    );
    Ok(Json(info))
}

/// Authenticated, bounded preview of a single enrolled native sample.
#[utoipa::path(get, path = "/api/voice-triggers/models/{provider}/{id}",
    params(("provider" = String, Path), ("id" = String, Path)),
    responses((status = 200, body = serde_json::Value), (status = 400, body = crate::shared::error::ErrorBody), (status = 404, body = crate::shared::error::ErrorBody))
)]
pub async fn preview_kws_sample(
    State(state): State<AppState>,
    Path((provider, id)): Path<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    if provider != "native_kws"
        || id.contains("..")
        || !std::path::Path::new(&id)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(AppError::bad_request(
            "Identificador de amostra KWS inválido",
        ));
    }
    let root = state.env.storage.data_root.join("models/kws");
    if !root.is_dir() {
        return Err(AppError::not_found("Amostra KWS não encontrada"));
    }
    let path = crate::shared::security::assert_scoped_path(&root, &root.join(&id))?;
    if !path.is_file() {
        return Err(AppError::not_found("Amostra KWS não encontrada"));
    }
    if tokio::fs::metadata(&path).await?.len() > MAX_KWS_MODEL_BYTES as u64 {
        return Err(AppError::bad_request("Amostra KWS excede 10 MiB"));
    }
    let bytes = tokio::fs::read(path).await?;
    if bytes.len() > MAX_KWS_MODEL_BYTES {
        return Err(AppError::bad_request("Amostra KWS excede 10 MiB"));
    }
    Ok(Json(
        json!({ "audioBase64": base64::engine::general_purpose::STANDARD.encode(bytes) }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/engine/models/summary",
    responses((status = 200, body = ModelStorageSummary))
)]
pub async fn get_model_storage_summary(
    State(state): State<AppState>,
) -> AppResult<Json<ModelStorageSummary>> {
    let summary = state
        .voice
        .sync_model_manager(&state.env.storage.data_root)?;
    Ok(Json(summary))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/engine/models/switch",
    request_body = SwitchVoiceModelRequest,
    responses(
        (status = 200, body = ManagedModelRecord),
        (status = 503, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn switch_active_voice_model(
    State(state): State<AppState>,
    Json(body): Json<SwitchVoiceModelRequest>,
) -> AppResult<Json<ManagedModelRecord>> {
    let voice = state.voice.clone();
    let data_root = state.env.storage.data_root.clone();
    let category = body.category;
    let model_id = body.model_id.clone();
    let record = tokio::task::spawn_blocking(move || {
        voice.switch_active_model(&data_root, category, &model_id)
    })
    .await
    .map_err(|err| voice_worker_error("model_manager", &err))??;

    state.broadcast(
        "voice_triggers.models.updated",
        json!({ "provider": record.manifest.provider, "id": record.manifest.id }),
    );
    state.broadcast(
        "voice_engine.providers.updated",
        json!({ "category": category, "modelId": record.manifest.id }),
    );
    Ok(Json(record))
}

#[utoipa::path(
    delete,
    path = "/api/voice-triggers/models/{provider}/{id}",
    params(
        ("provider" = String, Path, description = "Model provider (vosk | piper)"),
        ("id" = String, Path, description = "Model identifier")
    ),
    responses(
        (status = 200, body = OkResponse),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn delete_model(
    State(state): State<AppState>,
    Path((provider, id)): Path<(String, String)>,
) -> AppResult<Json<OkResponse>> {
    let voice = state.voice.clone();
    let data_root = state.env.storage.data_root.clone();
    let removed_provider = provider.clone();
    let removed_id = id.clone();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let settings = voice.repo().get_settings()?;
        remove_installed_model_checked(
            &data_root,
            &removed_provider,
            &removed_id,
            &settings,
            voice.whisper(),
        )?;
        let category = match removed_provider.as_str() {
            "piper" | "espeak-ng" => ProviderCategory::Tts,
            "native_kws" | "rustpotter" | "kws_onnx" => ProviderCategory::Kws,
            _ => ProviderCategory::Stt,
        };
        voice.on_model_uninstalled(category, &removed_id);
        Ok(())
    })
    .await
    .map_err(|error| voice_worker_error("model_manager", &error))??;
    state.broadcast(
        "voice_triggers.models.updated",
        json!({ "provider": provider, "id": id }),
    );
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers",
    responses((status = 200, body = Vec<VoiceTrigger>))
)]
pub async fn list_voice_triggers(
    State(state): State<AppState>,
) -> AppResult<Json<Vec<VoiceTrigger>>> {
    Ok(Json(state.voice.repo().list_triggers()?))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers",
    request_body = VoiceTriggerInput,
    responses(
        (status = 200, body = VoiceTrigger),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn create_voice_trigger(
    State(state): State<AppState>,
    Json(mut input): Json<VoiceTriggerInput>,
) -> AppResult<Json<VoiceTrigger>> {
    sanitize_trigger_input(&mut input);
    ActionRegistry::validate_trigger_input(&input)?;
    let created = state.voice.repo().create_trigger(&input)?;
    state.broadcast("voice_triggers.changed", json!({ "id": created.id }));
    Ok(Json(created))
}

#[utoipa::path(
    patch,
    path = "/api/voice-triggers/{id}",
    params(("id" = String, Path, description = "Voice trigger ID")),
    responses(
        (status = 200, body = VoiceTrigger),
        (status = 400, body = crate::shared::error::ErrorBody),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn update_voice_trigger(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateVoiceTriggerBody>,
) -> AppResult<Json<VoiceTrigger>> {
    let updated = match body {
        UpdateVoiceTriggerBody::Full(mut input) => {
            sanitize_trigger_input(&mut input);
            ActionRegistry::validate_trigger_input(&input)?;
            state.voice.repo().update_trigger(&id, &input)?
        }
        UpdateVoiceTriggerBody::Toggle { enabled } => {
            state.voice.repo().set_trigger_enabled(&id, enabled)?
        }
    }
    .ok_or_else(|| AppError::not_found("Voice trigger não encontrado"))?;

    state.broadcast("voice_triggers.changed", json!({ "id": updated.id }));
    Ok(Json(updated))
}

#[utoipa::path(
    delete,
    path = "/api/voice-triggers/{id}",
    params(("id" = String, Path, description = "Voice trigger ID")),
    responses(
        (status = 200, body = OkResponse),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn delete_voice_trigger(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<OkResponse>> {
    let removed = state.voice.repo().delete_trigger(&id)?;
    if !removed {
        return Err(AppError::not_found("Voice trigger não encontrado"));
    }
    state.broadcast("voice_triggers.changed", json!({ "id": id }));
    Ok(Json(OkResponse { ok: true }))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/{id}/duplicate",
    params(("id" = String, Path, description = "Voice trigger ID")),
    responses(
        (status = 200, body = VoiceTrigger),
        (status = 404, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn duplicate_voice_trigger(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> AppResult<Json<VoiceTrigger>> {
    let copy = state
        .voice
        .repo()
        .duplicate_trigger(&id)?
        .ok_or_else(|| AppError::not_found("Voice trigger não encontrado"))?;
    state.broadcast("voice_triggers.changed", json!({ "id": copy.id }));
    Ok(Json(copy))
}

#[utoipa::path(
    post,
    path = "/api/voice-triggers/simulate",
    request_body = SimulateVoiceRequest,
    responses(
        (status = 200, body = VoiceSimulationResult),
        (status = 400, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn simulate_voice_trigger(
    State(state): State<AppState>,
    Json(body): Json<SimulateVoiceRequest>,
) -> AppResult<Json<VoiceSimulationResult>> {
    let text = body.text.trim();
    if text.is_empty() || text.len() > 1000 {
        return Err(AppError::bad_request(
            "Texto de simulação deve ter entre 1 e 1000 caracteres",
        ));
    }

    let mut result = state
        .voice
        .simulate_text(text, body.dry_run, vec!["admin".to_owned()])?;

    if !body.dry_run
        && result.recognized
        && let Some(ref matched) = result.matched_trigger
    {
        let settings = state.voice.repo().get_settings()?;
        match ActionDispatcher::dispatch(
            &state,
            &matched.action,
            &result.parameters,
            &settings,
            "voice-simulator",
            Some("admin".to_owned()),
        )
        .await
        {
            Ok(detail) => result.message = detail,
            Err(err) => {
                result.message = format!("Erro ao executar ação: {err}");
            }
        }
    }

    state.broadcast("voice_triggers.executed", json!({}));
    state.broadcast("history.updated", json!({}));
    Ok(Json(result))
}

#[utoipa::path(
    get,
    path = "/api/voice-triggers/history",
    responses((status = 200, body = PaginatedResponse<VoiceHistoryEntry>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_voice_history(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<VoiceHistoryEntry>>> {
    let pagination = Pagination::from_query(&query)?;
    Ok(Json(state.voice.repo().list_history(pagination)?))
}

fn sanitize_trigger_input(input: &mut VoiceTriggerInput) {
    input.name = input.name.trim().to_owned();
    input.description = input.description.trim().to_owned();
    input.phrases = input
        .phrases
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    input.permissions = input
        .permissions
        .iter()
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    input.response_tts = input.response_tts.trim().to_owned();
}

fn validate_voice_settings(state: &AppState, settings: &mut VoiceSettings) -> AppResult<()> {
    settings.language = settings.language.trim().to_owned();
    settings.wake_word_provider = settings.wake_word_provider.trim().to_ascii_lowercase();
    settings.wake_word_model = settings.wake_word_model.trim().to_owned();
    settings.wake_word = settings.wake_word.trim().to_owned();
    settings.stt_provider = settings.stt_provider.trim().to_ascii_lowercase();
    settings.stt_model = settings.stt_model.trim().to_owned();
    settings.tts_provider = settings.tts_provider.trim().to_ascii_lowercase();
    settings.tts_model = settings.tts_model.trim().to_owned();
    settings.tts_voice = settings.tts_voice.trim().to_owned();
    settings.unrecognized_response_tts = settings.unrecognized_response_tts.trim().to_owned();

    if settings.unrecognized_response_tts.len() > 500 {
        return Err(AppError::bad_request(
            "Resposta quando não entender excede 500 caracteres",
        ));
    }

    if state
        .voice
        .provider_registry()
        .create_vad(&settings.vad_provider)
        .is_none()
    {
        return Err(AppError::bad_request("Provider VAD não registrado"));
    }
    if settings.language.len() < 2 || settings.language.len() > 20 {
        return Err(AppError::bad_request("Idioma inválido"));
    }
    if state
        .voice
        .provider_registry()
        .get_kws(&settings.wake_word_provider)
        .is_none()
    {
        return Err(AppError::bad_request(
            "Provider de Wake Word não registrado",
        ));
    }
    if settings.wake_word_model.is_empty() {
        return Err(AppError::bad_request("Modelo de Wake Word obrigatório"));
    }
    if settings.wake_word.is_empty() || settings.wake_word.len() > 100 {
        return Err(AppError::bad_request("Palavra de ativação inválida"));
    }
    if !(0.0..=1.0).contains(&settings.wake_word_sensitivity) {
        return Err(AppError::bad_request(
            "Sensibilidade da wake word deve estar entre 0 e 1",
        ));
    }
    if !(crate::domain::voice::configuration::MIN_WAKE_WORD_TIMEOUT_SECONDS
        ..=crate::domain::voice::configuration::MAX_WAKE_WORD_TIMEOUT_SECONDS)
        .contains(&settings.wake_word_timeout_seconds)
    {
        return Err(AppError::bad_request(
            "Timeout da wake word deve estar entre 1 e 60 segundos",
        ));
    }
    if !state
        .voice
        .provider_registry()
        .get_stt(&settings.stt_provider)
        .is_some_and(|provider| provider.capabilities().offline)
    {
        return Err(AppError::bad_request(
            "Selecione um provider STT offline registrado",
        ));
    }
    validate_voice_parameters(settings)?;
    if settings.stt_model.is_empty() {
        return Err(AppError::bad_request("Modelo STT obrigatório"));
    }
    if settings.tts_provider == "espeak" {
        "espeak-ng".clone_into(&mut settings.tts_provider);
    }
    let is_local_tts = matches!(settings.tts_provider.as_str(), "piper" | "espeak-ng");
    let commercial_kind = CommercialTtsKind::from_id(&settings.tts_provider);
    if !is_local_tts && commercial_kind.is_none() {
        return Err(AppError::bad_request(
            "Provider TTS não suportado (use 'piper', 'espeak-ng' ou um provider remoto habilitado)",
        ));
    }
    if let Some(kind) = commercial_kind {
        let cfg = state.voice.repo().get_provider_config("tts", kind.id())?;
        if !cfg.as_ref().is_some_and(|c| c.enabled) {
            return Err(AppError::bad_request(format!(
                "Provider TTS '{}' está desativado. Ative e configure-o em Providers & Integrações antes de selecioná-lo.",
                kind.display_name()
            )));
        }
        if settings.tts_voice.is_empty()
            && let Some(saved_voice) = cfg.and_then(|c| c.data.voice_id)
        {
            settings.tts_voice = saved_voice;
        }
    }
    if settings.tts_model.is_empty() || settings.tts_voice.is_empty() {
        return Err(AppError::bad_request("Modelo e voz TTS são obrigatórios"));
    }
    Ok(())
}

fn voice_worker_error(category: &str, error: &tokio::task::JoinError) -> AppError {
    crate::domain::voice::engine::VoiceError::fatal(
        "voice_worker",
        format!(
            "Worker encerrado: panic={}, cancelado={}",
            error.is_panic(),
            error.is_cancelled(),
        ),
    )
    .context(category, None, None)
    .into()
}

fn validate_voice_parameters(settings: &VoiceSettings) -> AppResult<()> {
    if !(1..=8).contains(&settings.whisper_threads) {
        return Err(AppError::bad_request(
            "Quantidade de threads do Whisper deve estar entre 1 e 8",
        ));
    }

    if !(0.25..=4.0).contains(&settings.tts_speed) {
        return Err(AppError::bad_request(
            "Velocidade TTS deve estar entre 0.25 e 4.0",
        ));
    }
    if settings.tts_volume > 100 {
        return Err(AppError::bad_request("Volume TTS deve estar entre 0 e 100"));
    }
    if !(1..=32).contains(&settings.max_concurrent_sessions) {
        return Err(AppError::bad_request(
            "Limite de sessões deve estar entre 1 e 32",
        ));
    }
    Ok(())
}
