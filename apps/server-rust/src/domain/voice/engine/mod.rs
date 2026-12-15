//! Pure-domain Voice Engine contracts, provider registry, explicit session state machine,
//! and bounded TTS synthesis cache.
//!
//! Architectural boundary rule: modules under `domain::voice::engine` MUST NOT import
//! concrete infrastructure (`teamspeak`, `axum`, `rusqlite`, `whisper_rs`, `earshot`,
//! `std::process::Command`, or commercial SDKs).

pub mod audio_convert;
pub mod cache;
pub mod contracts;
pub mod errors;
pub mod model_manager;
pub mod registry;
pub mod session;
pub mod supervisor;

pub use audio_convert::{
    MAX_VOICE_AUDIO_SAMPLES_16K, MAX_VOICE_AUDIO_UPLOAD_BYTES, convert_pcm_to_16k_mono,
    parse_wav_to_canonical_16k_mono,
};
pub use cache::{BoundedTtsCache, CachedTtsEntry, TtsCacheKey};
pub use contracts::{
    ActivationPolicy, AudioFormat, AudioFrame, AudioInputPort, AudioOutputPort, AudioSource,
    KwsDetection, ModelManifest, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, SttProvider, SynthesisRequest, SynthesisResult, SystemVoiceClock,
    TranscriptionRequest, TranscriptionResult, TtsProvider, VadProvider, VoiceClock, VoiceError,
    VoiceErrorKind, WakeWordDetector,
};
pub use model_manager::{
    ManagedModelRecord, ModelLifecycleStatus, ModelManager, ModelStorageSummary,
};
pub use registry::VoiceProviderRegistry;
pub use session::{
    SessionCloseReason, SessionTransitionError, VoiceSessionOrchestrator, VoiceSessionSnapshot,
    VoiceSessionState,
};
pub use supervisor::{
    WorkerHealthSnapshot, WorkerLifecycleState, WorkerSupervisor, WorkerSupervisorPolicy,
    classify_exit_signal,
};
