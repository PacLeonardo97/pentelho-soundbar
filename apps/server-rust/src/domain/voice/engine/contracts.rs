use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Monotonic clock port decoupling Voice Engine session deadlines from wall-clock
/// or real-time sleeps, enabling deterministic controlled-clock testing.
pub trait VoiceClock: Send + Sync {
    fn now(&self) -> Instant;
}

/// Default production monotonic clock backed by [`std::time::Instant::now`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemVoiceClock;

impl VoiceClock for SystemVoiceClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Canonical audio format descriptor for Voice Engine ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AudioFormat {
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
}

impl AudioFormat {
    /// Canonical internal format for VAD, KWS, and STT: 16 kHz mono signed 16-bit PCM.
    pub const CANONICAL_VOICE_16K_MONO: Self = Self {
        sample_rate_hz: 16_000,
        channels: 1,
        bits_per_sample: 16,
    };
}

/// Origin of an audio stream or voice session (decouples the engine from `TeamSpeak`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioSource {
    TeamSpeak {
        channel_id: Option<String>,
        client_id: u16,
        user_uid: Option<String>,
    },
    Browser {
        session_id: String,
        user_id: String,
    },
    HttpUpload {
        request_id: String,
    },
    TestFixture {
        label: String,
    },
}

impl AudioSource {
    /// Stable isolation key ensuring a session from one user/origin can never authorize another.
    #[must_use]
    pub fn isolation_key(&self) -> String {
        match self {
            Self::TeamSpeak {
                client_id,
                user_uid,
                ..
            } => {
                if let Some(uid) = user_uid
                    && !uid.trim().is_empty()
                {
                    format!("ts:uid:{uid}")
                } else {
                    format!("ts:clid:{client_id}")
                }
            }
            Self::Browser {
                session_id,
                user_id,
            } => format!("browser:{user_id}:{session_id}"),
            Self::HttpUpload { request_id } => format!("http:{request_id}"),
            Self::TestFixture { label } => format!("test:{label}"),
        }
    }
}

/// Timestamped PCM audio frame/segment passed between decoupled Voice Engine stages.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub source: AudioSource,
    pub format: AudioFormat,
    pub captured_at: Instant,
    pub samples_i16: Vec<i16>,
}

impl AudioFrame {
    #[must_use]
    pub fn canonical_16k(source: AudioSource, captured_at: Instant, samples_i16: Vec<i16>) -> Self {
        Self {
            source,
            format: AudioFormat::CANONICAL_VOICE_16K_MONO,
            captured_at,
            samples_i16,
        }
    }

    /// Returns `true` if this audio was captured strictly before `window_opened_at`,
    /// preventing stale audio from previous turns from executing in a new session.
    #[must_use]
    pub fn is_stale_for(&self, window_opened_at: Instant) -> bool {
        self.captured_at < window_opened_at
    }

    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        let rate = u64::from(self.format.sample_rate_hz.max(1));
        let channels = u64::from(self.format.channels.max(1));
        let frames = (self.samples_i16.len() as u64) / channels;
        (frames * 1000) / rate
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCategory {
    Vad,
    Kws,
    Stt,
    Tts,
}

/// Explicit provider lifecycle state (never conflates "compiled/registered" with "operational").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLifecycleState {
    Registered,
    Configured,
    Initialized,
    Operational,
    Unavailable,
    Recovering,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub streaming: bool,
    pub offline: bool,
    pub supports_custom_models: bool,
    pub commercial_opt_in: bool,
    pub languages: Vec<String>,
    pub sample_rates_hz: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    pub provider_id: String,
    pub display_name: String,
    pub category: ProviderCategory,
    pub state: ProviderLifecycleState,
    pub capabilities: ProviderCapabilities,
    pub latency_ms: Option<i64>,
    pub detail: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VoiceErrorKind {
    Recoverable,
    Fatal,
}

pub use super::errors::VoiceError;

/// Wake-word activation policy (`Isolated` is the default safe policy).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivationPolicy {
    /// Wake word must be spoken as an isolated activation ("Pentelho") -> bot acknowledges ->
    /// listening window opens for the command.
    #[default]
    Isolated,
    /// Allows wake word followed immediately by command in the same utterance
    /// ("Pentelho, toca música do Queen"), while still rejecting wake word in the middle
    /// of unrelated sentences.
    SinglePhrase,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KwsDetection {
    pub detected: bool,
    pub provider_id: String,
    pub wake_word: String,
    /// Confidence in `[0.0, 1.0]` when provided by the detector; `None` when the detector
    /// did not supply a real score (unknown confidence is NEVER treated as 1.0).
    pub score: Option<f64>,
    pub latency_ms: i64,
    pub trailing_command_text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TranscriptionRequest {
    pub model_id: String,
    pub language: String,
    pub threads: u8,
    pub timeout_ms: u64,
    pub initial_prompt: Option<String>,
    pub audio: AudioFrame,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionResult {
    pub provider_id: String,
    pub text: String,
    pub confidence: Option<f64>,
    pub language_detected: Option<String>,
    pub latency_ms: i64,
}

#[derive(Debug, Clone)]
pub struct SynthesisRequest {
    pub text: String,
    pub provider_id: String,
    pub model_id: String,
    pub voice: String,
    pub language: String,
    pub speaker_id: Option<u32>,
    pub speed: f64,
    pub volume: u8,
}

#[derive(Debug, Clone)]
pub struct SynthesisResult {
    pub provider_id: String,
    pub wav_path: PathBuf,
    pub format: AudioFormat,
    pub latency_ms: i64,
    pub cache_hit: bool,
}

/// Versioned metadata manifest for any managed Voice Engine model (VAD/KWS/STT/TTS).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifest {
    pub schema_version: u16,
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: ProviderCategory,
    pub provider: String,
    pub architecture: String,
    pub version: String,
    pub format: String,
    pub languages: Vec<String>,
    pub sample_rate_hz: Option<u32>,
    pub quantization: Option<String>,
    pub required_files: Vec<String>,
    pub optional_files: Vec<String>,
    pub sha256: Option<String>,
    pub disk_bytes: u64,
    pub estimated_ram_mb: Option<u32>,
    pub license: String,
    pub commercial_restrictions: Option<String>,
    pub supported_arches: Vec<String>,
}

/// Port for receiving audio from any origin (`TeamSpeak`, browser WebSocket, HTTP upload, test).
pub trait AudioInputPort: Send + Sync {
    fn source_kind(&self) -> &'static str;
    fn is_connected(&self) -> bool;
}

/// Port for playing synthesized audio to an output sink without coupling TTS to `TeamSpeak`.
pub trait AudioOutputPort: Send + Sync {
    fn sink_kind(&self) -> &'static str;
    fn is_ready(&self) -> bool;
}

/// Voice Activity Detection contract (independent of KWS, STT, and TTS).
pub trait VadProvider: Send {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    fn health(&self) -> ProviderHealth;
    fn push_frame(&mut self, frame: &AudioFrame) -> Vec<AudioFrame>;
    fn flush(&mut self, source: &AudioSource, captured_at: Instant) -> Option<AudioFrame>;
    fn reset(&mut self);
}

/// Keyword Spotting (Wake Word) contract strictly separated from STT.
pub trait WakeWordDetector: Send + Sync {
    /// Acoustic enrollment can bind a model to a word; grammar-based engines need not.
    fn model_wake_word(&self, _model_id: &str) -> Option<String> {
        None
    }

    fn activate_model(&self, model_id: &str) -> Result<(), VoiceError> {
        Err(
            VoiceError::recoverable(self.id(), "Provider KWS não suporta ativação de modelos")
                .context("kws", Some(model_id), None),
        )
    }
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    fn health(&self) -> ProviderHealth;
    fn detect(
        &self,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        policy: ActivationPolicy,
    ) -> Result<KwsDetection, VoiceError>;
    fn reset(&self);
    /// Reloads custom wake-word acoustic templates from disk when supported.
    fn reload_templates(&self) -> usize {
        0
    }
}

/// Speech-to-Text contract strictly separated from KWS and session orchestration.
pub trait SttProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    fn health(&self) -> ProviderHealth;
    fn transcribe(&self, req: &TranscriptionRequest) -> Result<TranscriptionResult, VoiceError>;
    /// Optional restricted-grammar transcription; defaults to free `transcribe`.
    fn transcribe_restricted(
        &self,
        req: &TranscriptionRequest,
        _grammar: &[String],
    ) -> Result<TranscriptionResult, VoiceError> {
        self.transcribe(req)
    }
    /// Preloads `model_id` into live runtime memory when supported by the provider.
    fn preload_model(&self, model_id: &str) -> Result<(), VoiceError> {
        Err(
            VoiceError::recoverable(self.id(), "Provider não suporta carregamento de modelos")
                .context("stt", Some(model_id), None),
        )
    }
    /// Releases any resident model from live runtime memory to reclaim RAM.
    fn unload_model(&self) {}
    /// Returns `true` if `model_id` is currently resident in live runtime memory.
    fn is_model_loaded(&self, _model_id: &str) -> bool {
        false
    }
}

/// Text-to-Speech contract decoupled from playback sinks.
pub trait TtsProvider: Send + Sync {
    fn fallback_request(&self, primary: &SynthesisRequest) -> SynthesisRequest {
        let mut request = primary.clone();
        self.id().clone_into(&mut request.provider_id);
        request
    }
    fn validate_model(&self, model_id: &str) -> Result<(), VoiceError> {
        Err(
            VoiceError::recoverable(self.id(), "Provider não suporta validação de modelos")
                .context("tts", Some(model_id), None),
        )
    }
    fn invalidate_model(&self, _model_id: &str) {}
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> ProviderCapabilities;
    fn health(&self) -> ProviderHealth;
    fn synthesize(&self, req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError>;
}
