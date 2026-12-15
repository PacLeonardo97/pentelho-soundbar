use std::sync::{Arc, Mutex};

use soundbot_server::domain::voice::ports::{
    LocalTtsSynthesizer, TtsSynthesisRequest, TtsSynthesisResult, UnavailableAudioDecoder,
    VoiceProvider,
};
use soundbot_server::domain::voice::service::{VoiceTriggerService, WAKE_WORD_PROMPT_TEXT};
use soundbot_server::domain::voice::tts::LocalTtsService;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::voice_triggers::VoiceSettings;
use soundbot_server::shared::error::{AppError, AppResult};

use super::MockVoskRecognizer;

/// Recording TTS mock used to verify Stage 0 baseline behavior (provider selection,
/// voice/model/speed/volume preservation, and Piper -> eSpeak NG fallback).
#[derive(Default)]
struct RecordingTts {
    calls: Mutex<Vec<TtsSynthesisRequest>>,
    fail_piper: bool,
}

impl LocalTtsSynthesizer for RecordingTts {
    fn synthesize(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        self.calls
            .lock()
            .expect("recording tts lock")
            .push(req.clone());
        if self.fail_piper && req.provider.eq_ignore_ascii_case("piper") {
            return Err(AppError::service_unavailable("Piper model missing"));
        }
        Ok(TtsSynthesisResult {
            wav_path: std::path::PathBuf::from("/tmp/fake-baseline.wav"),
            latency_ms: 5,
        })
    }

    fn probe_providers(&self) -> Vec<VoiceProvider> {
        vec![
            VoiceProvider {
                id: "piper".to_owned(),
                name: "Piper TTS (Local Offline)".to_owned(),
                kind: "tts".to_owned(),
                available: !self.fail_piper,
                latency_ms: Some(1),
                error: None,
            },
            VoiceProvider {
                id: "espeak-ng".to_owned(),
                name: "eSpeak NG (Local Offline)".to_owned(),
                kind: "tts".to_owned(),
                available: true,
                latency_ms: Some(1),
                error: None,
            },
        ]
    }
}

#[test]
fn stage0_tts_baseline_preserves_piper_parameters_and_wake_prompt() {
    let db = Database::open_in_memory().expect("db");
    let tts = Arc::new(RecordingTts {
        calls: Mutex::new(Vec::new()),
        fail_piper: false,
    });
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(MockVoskRecognizer::new("pentelho", 0.95)),
        tts.clone(),
        Arc::new(UnavailableAudioDecoder),
    );

    let settings = VoiceSettings {
        tts_enabled: true,
        tts_provider: "piper".to_owned(),
        tts_model: "pt-BR-razo-medium".to_owned(),
        tts_voice: "pt-BR-razo-medium".to_owned(),
        tts_speed: 1.15,
        tts_volume: 80,
        ..VoiceSettings::default()
    };

    let res = svc
        .synthesize_tts_with_fallback(WAKE_WORD_PROMPT_TEXT, &settings)
        .expect("piper synthesis ok");
    assert_eq!(res.latency_ms, 5);

    let calls = tts.calls.lock().expect("lock");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].provider, "piper");
    assert_eq!(calls[0].model, "pt-BR-razo-medium");
    assert_eq!(calls[0].voice, "pt-BR-razo-medium");
    assert!((calls[0].speed - 1.15).abs() < f64::EPSILON);
    assert_eq!(calls[0].volume, 80);
    assert_eq!(calls[0].text, "Como posso ajudar?");
}

#[test]
fn stage0_tts_baseline_falls_back_from_piper_to_espeak_ng_preserving_speed_and_volume() {
    let db = Database::open_in_memory().expect("db");
    let tts = Arc::new(RecordingTts {
        calls: Mutex::new(Vec::new()),
        fail_piper: true,
    });
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(MockVoskRecognizer::new("pentelho", 0.95)),
        tts.clone(),
        Arc::new(UnavailableAudioDecoder),
    );

    let settings = VoiceSettings {
        tts_enabled: true,
        tts_provider: "piper".to_owned(),
        tts_model: "pt-BR-razo-medium".to_owned(),
        tts_voice: "pt-BR-razo-medium".to_owned(),
        tts_speed: 1.0,
        tts_volume: 75,
        ..VoiceSettings::default()
    };

    let res = svc
        .synthesize_tts_with_fallback("Pausando a música.", &settings)
        .expect("fallback to espeak-ng succeeds");
    assert_eq!(res.latency_ms, 5);

    let calls = tts.calls.lock().expect("lock");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].provider, "piper");
    assert_eq!(calls[1].provider, "espeak-ng");
    assert_eq!(calls[1].voice, "pt-br");
    assert!((calls[1].speed - 1.0).abs() < f64::EPSILON);
    assert_eq!(calls[1].volume, 75);
}

#[test]
fn stage0_tts_baseline_rejects_empty_text_and_unknown_provider() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tts = LocalTtsService::from_env(dir.path());

    let empty = TtsSynthesisRequest {
        text: "   ".to_owned(),
        provider: "piper".to_owned(),
        model: "pt-BR-razo-medium".to_owned(),
        voice: "pt-BR-razo-medium".to_owned(),
        speed: 1.0,
        volume: 80,
    };
    assert!(tts.synthesize(&empty).is_err());

    let unknown = TtsSynthesisRequest {
        text: "Olá".to_owned(),
        provider: "cloud-unknown".to_owned(),
        model: String::new(),
        voice: String::new(),
        speed: 1.0,
        volume: 80,
    };
    assert!(tts.synthesize(&unknown).is_err());
}

#[test]
fn disabled_tts_fallback_calls_only_the_original_provider_and_preserves_diagnostic() {
    let tts = Arc::new(RecordingTts {
        calls: Mutex::new(Vec::new()),
        fail_piper: true,
    });
    let service = VoiceTriggerService::with_adapters(
        Database::open_in_memory().unwrap(),
        Arc::new(MockVoskRecognizer::new("", 0.0)),
        tts.clone(),
        Arc::new(UnavailableAudioDecoder),
    );
    let settings = VoiceSettings {
        tts_provider: "piper".into(),
        tts_model: "missing-model".into(),
        tts_voice: "voice".into(),
        tts_fallback_enabled: false,
        ..VoiceSettings::default()
    };
    let observed = Arc::new(Mutex::new(Vec::new()));
    let captured = observed.clone();
    service.set_diagnostic_observer(move |error, fallback| {
        captured
            .lock()
            .unwrap()
            .push((error.correlation_id.clone(), fallback.map(str::to_owned)));
    });
    let error = service
        .synthesize_tts_report("test", &settings)
        .unwrap_err();
    let AppError::Voice(error) = error else {
        panic!("structured diagnostic expected")
    };
    let calls = tts.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].provider, "piper");
    assert_eq!(error.provider, "piper");
    assert_eq!(error.model.as_deref(), Some("missing-model"));
    assert_eq!(
        *observed.lock().unwrap(),
        vec![(error.correlation_id.clone(), None)]
    );
}
