use std::f64::consts::PI;
use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use soundbot_server::app::build_router;
use soundbot_server::domain::auth::hash_password;
use soundbot_server::domain::voice::ports::{
    LocalTtsSynthesizer, RawTeamspeakVoicePacket, RecognitionHypothesis, SpeechRecognizer,
    TtsSynthesisRequest, TtsSynthesisResult, UnavailableAudioDecoder, VOICE_FRAME_SAMPLES_20MS,
    VOICE_SAMPLE_RATE_HZ, VoiceAudioDecoder, VoicePcmFrame, VoiceProvider,
};
use soundbot_server::domain::voice::service::{LiveVoiceOutcome, VoiceTriggerService};
use soundbot_server::domain::voice::trigger_engine::{TriggerRejection, normalize_text};
use soundbot_server::domain::voice::vad::EarshotVadSegmenter;
use soundbot_server::domain::voice::vosk::{build_restricted_grammar, build_wake_word_grammar};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::soundboard::{NewSound, SoundboardRepository};
use soundbot_server::infrastructure::repositories::voice_triggers::{
    VoiceActionParameters, VoiceMatchType, VoiceRecognitionMode, VoiceTriggerInput,
};
use soundbot_server::shared::error::{AppError, AppResult};

#[path = "voice_triggers/http_support.rs"]
mod http_support;
use http_support::{login_as, send_json, test_state};

/// Test-only mock `SpeechRecognizer` (never used in production) to deterministically test
/// restricted grammar, free mode, wake word, and trigger pipeline without requiring libvosk on CI.
struct MockVoskRecognizer {
    response_text: String,
    confidence: f64,
    restricted_calls: Mutex<Vec<Vec<String>>>,
    free_calls: Mutex<usize>,
}

impl MockVoskRecognizer {
    fn new(text: &str, confidence: f64) -> Self {
        Self {
            response_text: text.to_owned(),
            confidence,
            restricted_calls: Mutex::new(Vec::new()),
            free_calls: Mutex::new(0),
        }
    }
}

impl SpeechRecognizer for MockVoskRecognizer {
    fn recognize_restricted(
        &self,
        _pcm_16k_mono: &[i16],
        grammar: &[String],
    ) -> AppResult<RecognitionHypothesis> {
        self.restricted_calls
            .lock()
            .expect("lock")
            .push(grammar.to_vec());
        Ok(RecognitionHypothesis {
            text: self.response_text.clone(),
            confidence: self.confidence,
            latency_ms: 12,
        })
    }

    fn recognize_free(&self, _pcm_16k_mono: &[i16]) -> AppResult<RecognitionHypothesis> {
        *self.free_calls.lock().expect("lock") += 1;
        Ok(RecognitionHypothesis {
            text: self.response_text.clone(),
            confidence: self.confidence,
            latency_ms: 18,
        })
    }

    fn probe(&self) -> VoiceProvider {
        VoiceProvider {
            id: "vosk".to_owned(),
            name: "Vosk Mock (Test Only)".to_owned(),
            kind: "stt".to_owned(),
            available: true,
            latency_ms: Some(10),
            error: None,
        }
    }
}

struct MockTts;
impl LocalTtsSynthesizer for MockTts {
    fn synthesize(&self, _req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        Err(AppError::service_unavailable("mock tts"))
    }
    fn probe_providers(&self) -> Vec<VoiceProvider> {
        Vec::new()
    }
}

struct MockReadyDecoder;
impl VoiceAudioDecoder for MockReadyDecoder {
    fn decode_to_16k_mono(&self, _packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>> {
        Ok(None)
    }
    fn is_available(&self) -> bool {
        true
    }
    fn unavailable_reason(&self) -> Option<String> {
        None
    }
}

/// Generates a synthetic speech-like 16 kHz PCM signal (multi-harmonic formant burst)
/// followed by silence so WebRTC VAD detects speech onset and utterance completion.
fn generate_speech_and_silence_pcm() -> Vec<i16> {
    let speech_frames = 35usize; // 700 ms of speech-like vocal formants
    let silence_frames = 60usize; // 1200 ms trailing silence
    let mut samples =
        Vec::with_capacity((speech_frames + silence_frames) * VOICE_FRAME_SAMPLES_20MS);

    let speech_samples = speech_frames * VOICE_FRAME_SAMPLES_20MS;
    let mut phase_f0 = 0.0f64;
    for i in 0..speech_samples {
        let i_u32 = u32::try_from(i).expect("fits u32");
        let t = f64::from(i_u32) / f64::from(VOICE_SAMPLE_RATE_HZ);
        let env = (0.5 + 0.5 * (2.0 * PI * 3.5 * t).sin()).powf(0.6);
        let f0 = 140.0 + 15.0 * (2.0 * PI * 1.2 * t).sin();
        phase_f0 += 2.0 * PI * f0 / f64::from(VOICE_SAMPLE_RATE_HZ);
        let mut sig = 0.0f64;
        for h in 1..=14 {
            let hf = f0 * f64::from(h);
            let f1 = (-((hf - 650.0) / 180.0).powi(2)).exp();
            let f2 = 0.7 * (-((hf - 1450.0) / 260.0).powi(2)).exp();
            let f3 = 0.35 * (-((hf - 2550.0) / 320.0).powi(2)).exp();
            sig += (0.15 + f1 + f2 + f3) * (phase_f0 * f64::from(h)).sin();
        }
        let scaled = (sig * env * 2200.0).clamp(-28000.0, 28000.0);
        #[allow(clippy::cast_possible_truncation)]
        samples.push(scaled.round() as i16);
    }
    samples.resize(
        (speech_frames + silence_frames) * VOICE_FRAME_SAMPLES_20MS,
        0,
    );
    samples
}

#[path = "voice_triggers/api.rs"]
mod api;

#[path = "voice_triggers/recognition.rs"]
mod recognition;

#[path = "voice_triggers/actions.rs"]
mod actions;

#[path = "voice_triggers/models.rs"]
mod models;

#[path = "voice_triggers/observability.rs"]
mod observability;

#[path = "voice_triggers/tts_baseline.rs"]
mod tts_baseline;

#[path = "voice_triggers/engine_core.rs"]
mod engine_core;

#[path = "voice_triggers/command_timeout.rs"]
mod command_timeout;
