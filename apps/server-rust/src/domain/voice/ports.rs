use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::shared::error::{AppError, AppResult};

/// Required sample rate (Hz) for both WebRTC VAD and Vosk (`vosk-model-small-pt-0.3`).
pub const VOICE_SAMPLE_RATE_HZ: u32 = 16_000;

/// 20 ms frame size at 16 kHz mono s16le PCM (`16000 * 0.020 = 320` samples).
pub const VOICE_FRAME_SAMPLES_20MS: usize = 320;

/// Raw `TeamSpeak` S2C `PT_VOICE` packet payload before media decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTeamspeakVoicePacket {
    pub received_at: std::time::Instant,
    pub client_id: u16,
    pub codec: u8,
    pub opus_payload: Vec<u8>,
}

/// Decoded 16 kHz mono signed 16-bit PCM frame attributed to a `TeamSpeak` speaker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoicePcmFrame {
    pub speaker_id: u16,
    pub speaker_uid: Option<String>,
    pub speaker_name: Option<String>,
    pub speaker_roles: Vec<String>,
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

pub type DecodePacketFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<Option<Vec<i16>>>> + Send + 'a>>;

/// Port isolating Opus -> 16 kHz mono PCM decoding from Streamforge media infrastructure.
pub trait VoiceAudioDecoder: Send + Sync {
    fn reset(&self) {}
    fn reset_cutoff(&self) -> Option<std::time::Instant> {
        None
    }

    fn ingest_packet<'a>(&'a self, packet: &'a RawTeamspeakVoicePacket) -> DecodePacketFuture<'a> {
        Box::pin(async move { self.decode_to_16k_mono(packet) })
    }
    fn decode_to_16k_mono(&self, packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>>;
    fn is_available(&self) -> bool;
    fn unavailable_reason(&self) -> Option<String>;
}

/// Default decoder used until `streamforge-rs` exposes the `TeamSpeak` Opus->PCM ingress adapter.
/// Honestly reports unavailability instead of faking live audio capture.
#[derive(Debug, Default)]
pub struct UnavailableAudioDecoder;

impl VoiceAudioDecoder for UnavailableAudioDecoder {
    fn decode_to_16k_mono(&self, _packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>> {
        Err(AppError::service_unavailable(
            "Decodificador de entrada Opus->PCM do TeamSpeak ainda não integrado ao Streamforge",
        ))
    }

    fn is_available(&self) -> bool {
        false
    }

    fn unavailable_reason(&self) -> Option<String> {
        Some(
            "Aguardando integração do adapter Opus->PCM (Streamforge) para captura de voz ao vivo no TeamSpeak"
                .to_owned(),
        )
    }
}

/// Port isolating local TTS WAV playback from generic media playback internals.
pub trait VoiceAudioOutput: Send + Sync {
    fn play_wav_file(&self, path: &Path, volume_percent: u8) -> AppResult<()>;
}

/// Result produced by an offline speech recognizer (Vosk).
#[derive(Debug, Clone, PartialEq)]
pub struct RecognitionHypothesis {
    pub text: String,
    pub confidence: f64,
    pub latency_ms: i64,
}

/// Health snapshot for an STT or TTS provider reported by `GET /api/voice-triggers/providers`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceProvider {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub available: bool,
    pub latency_ms: Option<i64>,
    pub error: Option<String>,
}

/// Port for offline speech recognition (Vosk in restricted or free mode).
pub trait SpeechRecognizer: Send + Sync {
    fn lifecycle_state(&self) -> super::engine::ProviderLifecycleState {
        if self.probe().available {
            super::engine::ProviderLifecycleState::Configured
        } else {
            super::engine::ProviderLifecycleState::Unavailable
        }
    }

    fn recognize_model(
        &self,
        _model_id: &str,
        pcm: &[i16],
        grammar: Option<&[String]>,
    ) -> AppResult<RecognitionHypothesis> {
        grammar.map_or_else(
            || self.recognize_free(pcm),
            |grammar| self.recognize_restricted(pcm, grammar),
        )
    }

    fn preload_model(&self, _model_id: &str) -> AppResult<()> {
        Err(AppError::service_unavailable(
            "Este reconhecedor não suporta troca de modelo",
        ))
    }
    fn unload_model(&self) {}
    fn is_model_loaded(&self, _model_id: &str) -> bool {
        false
    }
    fn recognize_restricted(
        &self,
        pcm_16k_mono: &[i16],
        grammar: &[String],
    ) -> AppResult<RecognitionHypothesis>;

    fn recognize_free(&self, pcm_16k_mono: &[i16]) -> AppResult<RecognitionHypothesis>;

    fn probe(&self) -> VoiceProvider;
}

/// Request to synthesize local offline TTS audio.
#[derive(Debug, Clone, PartialEq)]
pub struct TtsSynthesisRequest {
    pub text: String,
    pub provider: String,
    pub model: String,
    pub voice: String,
    pub speed: f64,
    pub volume: u8,
}

/// Output produced by local offline TTS synthesis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtsSynthesisResult {
    pub wav_path: PathBuf,
    pub latency_ms: i64,
}

/// Port for local offline Text-to-Speech (`piper`, `espeak-ng`).
pub trait LocalTtsSynthesizer: Send + Sync {
    fn validate_model(&self, _provider: &str, _model_id: &str) -> AppResult<()> {
        Err(AppError::service_unavailable(
            "Este sintetizador não suporta validação de modelo",
        ))
    }
    fn invalidate_model(&self, _model_id: &str) {}
    fn synthesize(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult>;
    fn probe_providers(&self) -> Vec<VoiceProvider>;
}

pub const DEFAULT_WHISPER_MODEL: &str = "ggml-base-q5_1.bin";
pub const DEFAULT_WHISPER_THREADS: u8 = 2;
pub const DEFAULT_WHISPER_TIMEOUT_MS: u64 = 12_000;

/// Explicit lifecycle state of the offline Whisper engine so health/status never conflates
/// "file exists on disk" with "native engine initialized and operational".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhisperEngineState {
    Unavailable,
    Installed,
    Validated,
    Loaded,
    Operational,
    Failed(String),
}

impl WhisperEngineState {
    #[must_use]
    pub fn as_label(&self) -> &'static str {
        match self {
            Self::Unavailable => "indisponível",
            Self::Installed => "instalado",
            Self::Validated => "validado",
            Self::Loaded => "carregado",
            Self::Operational => "operacional",
            Self::Failed(_) => "falha",
        }
    }
}

/// Options controlling a single offline Whisper command transcription.
#[derive(Debug, Clone)]
pub struct WhisperTranscribeOptions {
    pub model_id: String,
    /// `"auto"` for automatic language detection, or ISO-639-1 / BCP-47 (`"pt"`, `"pt-BR"`, `"en"`, `"es"`, ...).
    pub language: String,
    pub threads: u8,
    pub timeout_ms: u64,
    /// Optional short prompt hinting music/command domain without hallucinating phrases.
    pub initial_prompt: Option<String>,
}

impl Default for WhisperTranscribeOptions {
    fn default() -> Self {
        Self {
            model_id: DEFAULT_WHISPER_MODEL.to_owned(),
            language: "auto".to_owned(),
            threads: DEFAULT_WHISPER_THREADS,
            timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
            initial_prompt: None,
        }
    }
}

/// Runtime observability and eviction port; native inference remains behind `SttProvider`.
pub trait WhisperRuntime: Send + Sync {
    fn probe(&self, model_id: &str) -> VoiceProvider;
    fn engine_state(&self) -> WhisperEngineState;
    fn loaded_model_id(&self) -> Option<String>;
    fn is_model_loaded(&self, model_id: &str) -> bool;
    fn unload(&self);
}

pub trait ProviderConfigurator: Send + Sync {
    fn configure(
        &self,
        repository: &dyn super::configuration::VoiceRepository,
        registry: &super::engine::VoiceProviderRegistry,
        output_dir: &Path,
    );
}

pub trait VoiceModelCatalog: Send + Sync {
    fn inventory(
        &self,
        data_root: &Path,
        settings: &super::configuration::VoiceSettings,
        whisper: &dyn WhisperRuntime,
    ) -> Vec<(
        super::engine::ModelManifest,
        super::engine::ModelLifecycleStatus,
    )>;
}

/// Reject overlapping native work rather than accumulating blocked inference tasks.
pub fn try_voice_operation<'a>(
    mutex: &'a std::sync::Mutex<()>,
    provider: &str,
) -> AppResult<std::sync::MutexGuard<'a, ()>> {
    match mutex.try_lock() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::Poisoned(error)) => Ok(error.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => Err(super::engine::VoiceError::recoverable(
            provider,
            "Provider ocupado; outra solicitação está em processamento",
        )
        .context("stt", None, None)
        .into()),
    }
}
