use std::path::PathBuf;
use std::time::Instant;

use soundbot_server::domain::voice::ports::{UnavailableAudioDecoder, VOICE_FRAME_SAMPLES_20MS};
use soundbot_server::domain::voice::service::VoiceTriggerService;
use soundbot_server::domain::voice::whisper::{
    WhisperEngineState, WhisperRecognizer, WhisperTranscribeOptions,
};
use soundbot_server::infrastructure::db::Database;

use super::{MockTts, MockVoskRecognizer, generate_speech_and_silence_pcm};

#[test]
fn decoupled_vad_segmentation_handles_multi_speaker_burst_without_blocking_ingress() {
    let db = Database::open_in_memory().expect("db");
    let recognizer = std::sync::Arc::new(MockVoskRecognizer::new("pentelho pausar", 0.95));
    let service = VoiceTriggerService::with_adapters(
        db,
        recognizer,
        std::sync::Arc::new(MockTts),
        std::sync::Arc::new(UnavailableAudioDecoder),
    );

    let speech = generate_speech_and_silence_pcm();
    let started = Instant::now();
    let mut speaker_segments = [0usize; 3];

    // Interleave 20 ms TeamSpeak chunks from 3 simultaneous speakers on the fast ingress path.
    for chunk in speech.chunks(VOICE_FRAME_SAMPLES_20MS) {
        for (idx, speaker_id) in [101u16, 102u16, 103u16].into_iter().enumerate() {
            speaker_segments[idx] += service.segment_pcm_samples(speaker_id, chunk).len();
        }
    }
    for (idx, speaker_id) in [101u16, 102u16, 103u16].into_iter().enumerate() {
        if service.flush_vad_utterance(speaker_id).is_some() {
            speaker_segments[idx] += 1;
        }
    }
    let elapsed = started.elapsed();

    for (idx, count) in speaker_segments.into_iter().enumerate() {
        assert!(
            count >= 1,
            "speaker {idx} must yield at least 1 segmented utterance independently"
        );
    }
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "fast VAD ingress for 3 simultaneous speakers took too long: {elapsed:?}"
    );
}

#[test]
#[ignore = "requires a real Whisper model; enforced by the native integration CI step"]
fn real_whisper_models_load_infer_and_switch_cleanly_when_present() {
    let models_dir = std::env::var("WHISPER_TEST_MODELS_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/models/whisper"),
        PathBuf::from,
    );

    let model_id = ["ggml-base-q5_1.bin", "ggml-small.bin", "ggml-tiny.bin"]
        .into_iter()
        .find(|id| models_dir.join(id).is_file())
        .expect("install a Whisper model before running this explicit integration");
    let rec = WhisperRecognizer::with_worker_binary(
        models_dir.clone(),
        PathBuf::from(env!("CARGO_BIN_EXE_soundbot-server")),
    );
    assert_eq!(rec.engine_state(), WhisperEngineState::Unavailable);

    // 1. Preload the selected real model and measure load latency.
    let load_start = Instant::now();
    rec.preload_model(model_id)
        .expect("load selected real model");
    let load_ms = load_start.elapsed().as_millis();
    assert_eq!(rec.engine_state(), WhisperEngineState::Loaded);
    assert!(rec.is_model_loaded(model_id));

    // 2. Run 2 consecutive real inferences on speech-like PCM.
    let audio = generate_speech_and_silence_pcm();
    let opts = WhisperTranscribeOptions {
        model_id: model_id.to_owned(),
        language: "pt".to_owned(),
        threads: 2,
        timeout_ms: 15_000,
        initial_prompt: None,
    };
    let infer1_start = Instant::now();
    let _hyp1 = rec
        .transcribe_pcm(&audio, &opts)
        .expect("real Whisper inference #1");
    let infer1_ms = infer1_start.elapsed().as_millis();
    assert_eq!(rec.engine_state(), WhisperEngineState::Operational);

    let infer2_start = Instant::now();
    let _hyp2 = rec
        .transcribe_pcm(&audio, &opts)
        .expect("real Whisper inference #2");
    let infer2_ms = infer2_start.elapsed().as_millis();
    assert!(rec.probe(model_id).name.contains("operacional"));

    eprintln!(
        "[BENCH] whisper {model_id} ({}): load={}ms infer1={}ms infer2={}ms",
        std::env::consts::ARCH,
        load_ms,
        infer1_ms,
        infer2_ms
    );

    // 3. Switch to ggml-base.bin if also installed locally, verifying clean release & reload.
    let base_path = models_dir.join("ggml-base.bin");
    if base_path.is_file() {
        let base_load_start = Instant::now();
        rec.preload_model("ggml-base.bin")
            .expect("switch to real ggml-base.bin");
        let base_load_ms = base_load_start.elapsed().as_millis();
        assert!(rec.is_model_loaded("ggml-base.bin"));
        assert!(!rec.is_model_loaded(model_id));

        let base_infer_start = Instant::now();
        let _hyp3 = rec
            .transcribe_pcm(
                &audio,
                &WhisperTranscribeOptions {
                    model_id: "ggml-base.bin".to_owned(),
                    ..opts
                },
            )
            .expect("real Whisper base inference");
        let base_infer_ms = base_infer_start.elapsed().as_millis();
        eprintln!(
            "[BENCH] whisper ggml-base.bin ({}): load={}ms infer={}ms",
            std::env::consts::ARCH,
            base_load_ms,
            base_infer_ms
        );
    }

    // 4. Unload cleanly.
    rec.unload();
    assert!(rec.loaded_model_id().is_none());
    assert_eq!(rec.engine_state(), WhisperEngineState::Unavailable);
}

#[test]
fn registered_vad_preserves_capture_time_until_the_command_session_check() {
    use soundbot_server::domain::voice::{
        configuration::VoiceSettings,
        engine::{ActivationPolicy, AudioSource, SessionTransitionError, VoiceSessionOrchestrator},
    };
    use std::time::Duration;
    let directory = tempfile::tempdir().unwrap();
    let service = VoiceTriggerService::new(Database::open_in_memory().unwrap(), directory.path());
    service.apply_settings_live(&VoiceSettings {
        vad_provider: "energy_vad".to_owned(),
        ..VoiceSettings::default()
    });
    let captured_at = Instant::now().checked_sub(Duration::from_secs(10)).unwrap();
    let mut frames = Vec::new();
    for (index, samples) in generate_speech_and_silence_pcm()
        .chunks(VOICE_FRAME_SAMPLES_20MS)
        .enumerate()
    {
        frames.extend(service.segment_pcm_frames_at(
            41,
            samples,
            captured_at + Duration::from_millis(u64::try_from(index).unwrap() * 20),
        ));
    }
    if let Some(frame) = service.flush_vad_frame(41) {
        frames.push(frame);
    }
    assert!(!frames.is_empty());
    let source = AudioSource::TeamSpeak {
        channel_id: None,
        client_id: 41,
        user_uid: None,
    };
    let mut sessions = VoiceSessionOrchestrator::default();
    let now = Instant::now();
    sessions
        .on_wake_detected(
            source.clone(),
            uuid::Uuid::new_v4(),
            "vosk".to_owned(),
            ActivationPolicy::Isolated,
            true,
            now,
        )
        .unwrap();
    sessions.on_acknowledgement_finished(&source, now).unwrap();
    assert!(frames[0].captured_at < now);
    assert_eq!(
        sessions.begin_transcribing(&frames[0], now),
        Err(SessionTransitionError::StaleAudio)
    );
}
