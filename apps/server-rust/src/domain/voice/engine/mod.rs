//! Pure-domain Voice Engine contracts, provider registry, explicit session state machine,
//! and bounded TTS synthesis cache.
//!
//! Architectural boundary rule: modules under `domain::voice::engine` MUST NOT import
//! concrete infrastructure (`teamspeak`, `axum`, `rusqlite`, `whisper_rs`, `earshot`,
//! `std::process::Command`, or commercial SDKs).

pub mod cache;
pub mod contracts;
pub mod registry;
pub mod session;

pub use cache::{BoundedTtsCache, CachedTtsEntry, TtsCacheKey};
pub use contracts::{
    ActivationPolicy, AudioFormat, AudioFrame, AudioInputPort, AudioOutputPort, AudioSource,
    KwsDetection, ModelManifest, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, SttProvider, SynthesisRequest, SynthesisResult, TranscriptionRequest,
    TranscriptionResult, TtsProvider, VadProvider, VoiceError, VoiceErrorKind, WakeWordDetector,
};
pub use registry::VoiceProviderRegistry;
pub use session::{
    SessionCloseReason, SessionTransitionError, VoiceSessionOrchestrator, VoiceSessionSnapshot,
    VoiceSessionState,
};
