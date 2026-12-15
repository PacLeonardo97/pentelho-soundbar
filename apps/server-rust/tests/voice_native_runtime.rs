//! Explicit model-backed integration: run after setup-native-voice.sh.
use base64::Engine as _;
use serde_json::json;
use soundbot_server::domain::voice::engine::{
    WorkerSupervisorPolicy, parse_wav_to_canonical_16k_mono,
};
use soundbot_server::domain::voice::worker_ipc::SupervisedIpcWorker;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
#[ignore = "requires native setup and installed Cadu/Vosk models; run explicitly with --ignored"]
fn cadu_synthesis_and_resident_vosk_recognition_work_without_python_on_path() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let native = root.join("target/voice-native/install/bin");
    let model = root.join("data/models/piper/pt_BR-cadu-medium.onnx");
    let vosk = root.join("data/models/vosk-model-small-pt-0.3");
    assert!(
        model.is_file(),
        "Cadu model required for native compatibility validation"
    );
    assert!(vosk.is_dir(), "Portuguese Vosk model required");
    let dir = tempfile::tempdir().unwrap();
    let empty_path = dir.path().join("empty-path");
    std::fs::create_dir(&empty_path).unwrap();
    let wav = dir.path().join("native-cadu.wav");
    let mut piper = Command::new(native.join("piper_exe"))
        .arg("--model")
        .arg(model)
        .arg("--output_file")
        .arg(&wav)
        .args(["--length_scale", "1.0"])
        .env("PATH", &empty_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    piper
        .stdin
        .take()
        .unwrap()
        .write_all(
            "Como posso ajudar? Pentelho, toque música. O pai saiu de manhã e voltou à noite.\n"
                .as_bytes(),
        )
        .unwrap();
    let output = piper.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let audio = std::fs::read(&wav).unwrap();
    assert_eq!(&audio[..4], b"RIFF");
    let (pcm, _) = parse_wav_to_canonical_16k_mono(&audio).unwrap();
    assert!(pcm.len() > 16_000);
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut worker = SupervisedIpcWorker::new(
        "native-vosk-test",
        WorkerSupervisorPolicy::default(),
        Duration::from_secs(30),
    );
    worker
        .ensure_started(|| {
            let mut command = Command::new(native.join("soundbot-vosk-worker"));
            command.arg(&vosk).arg("16000").env("PATH", &empty_path);
            command
        })
        .unwrap();
    let pid = worker.worker_pid();
    for _ in 0..2 {
        let free_result: serde_json::Value = worker
            .request(&json!({"op":"recognize", "pcm_b64":encoded}), None)
            .unwrap();
        assert_eq!(free_result["ok"], true);
        let free_text = free_result["text"].as_str().unwrap();
        assert!(
            free_text.contains("ajudar")
                || free_text.contains("música")
                || free_text.contains("manhã")
                || free_text.contains("noite"),
            "free Portuguese recognition should transcribe known Cadu words, got: {free_text:?}"
        );
        assert!(free_result["confidence"].as_f64().unwrap() > 0.0);

        let restricted: serde_json::Value = worker
            .request(
                &json!({
                    "op": "recognize",
                    "pcm_b64": encoded,
                    "grammar": ["pentelho", "como posso ajudar", "toque música", "[unk]"]
                }),
                None,
            )
            .unwrap();
        assert_eq!(restricted["ok"], true);
        let restricted_text = restricted["text"].as_str().unwrap();
        assert!(
            restricted_text.contains("pentelho"),
            "restricted grammar recognition must detect wake word 'pentelho', got: {restricted_text:?} (free={free_text:?})"
        );
        assert!(restricted["confidence"].as_f64().unwrap() > 0.0);
        assert_eq!(
            worker.worker_pid(),
            pid,
            "model must stay resident in the same process"
        );
    }
    worker.stop();
    assert!(!worker.is_running());
}

#[cfg(unix)]
#[test]
#[ignore = "requires native setup and installed Cadu/Vosk models; run explicitly with --ignored"]
fn native_model_lifecycle_loads_replaces_rolls_back_and_unloads() {
    use soundbot_server::domain::voice::{
        ports::{LocalTtsSynthesizer, SpeechRecognizer},
        tts::LocalTtsService,
        vosk::VoskRecognizer,
    };
    use std::os::unix::fs::symlink;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    let models = temp.path().join("models");
    std::fs::create_dir_all(models.join("piper")).unwrap();
    for id in ["first", "second"] {
        symlink(
            root.join("data/models/vosk-model-small-pt-0.3"),
            models.join(id),
        )
        .unwrap();
    }
    std::fs::create_dir(models.join("corrupted")).unwrap();
    let recognizer = VoskRecognizer::new(
        root.join("target/voice-native/install/bin/soundbot-vosk-worker")
            .to_string_lossy()
            .into_owned(),
        models.join("first"),
        "first".into(),
    );
    recognizer.preload_model("first").unwrap();
    assert!(recognizer.is_model_loaded("first"));
    recognizer.preload_model("second").unwrap();
    assert!(recognizer.is_model_loaded("second"));
    assert!(!recognizer.is_model_loaded("first"));
    assert!(recognizer.preload_model("corrupted").is_err());
    assert!(
        recognizer.is_model_loaded("second"),
        "failed candidate must preserve the resident model"
    );
    recognizer.unload_model();
    assert!(!recognizer.is_model_loaded("second"));
    recognizer.recognize_free(&vec![0; 1600]).unwrap();
    assert!(
        recognizer.is_model_loaded("second"),
        "lazy loading must retain the selected model after eviction"
    );
    recognizer.unload_model();
    let piper = models.join("piper");
    for suffix in ["onnx", "onnx.json"] {
        symlink(
            root.join(format!("data/models/piper/pt_BR-cadu-medium.{suffix}")),
            piper.join(format!("valid.{suffix}")),
        )
        .unwrap();
        std::fs::write(
            piper.join(format!("corrupted.{suffix}")),
            b"corrupted model",
        )
        .unwrap();
    }
    let tts = LocalTtsService::from_env(temp.path());
    tts.validate_model("piper", "valid").unwrap();
    assert!(tts.validate_model("piper", "corrupted").is_err());
    assert_eq!(
        std::fs::read_dir(temp.path().join("tts-cache"))
            .unwrap()
            .count(),
        0,
        "validation must clean up generated audio"
    );
    let database = soundbot_server::infrastructure::db::Database::open_in_memory().unwrap();
    let voice = soundbot_server::domain::voice::service::VoiceTriggerService::new(
        database.clone(),
        temp.path(),
    );
    voice
        .switch_active_model(
            temp.path(),
            soundbot_server::domain::voice::engine::ProviderCategory::Tts,
            "valid",
        )
        .unwrap();
    assert_eq!(voice.repo().get_settings().unwrap().tts_model, "valid");
    assert!(
        voice
            .switch_active_model(
                temp.path(),
                soundbot_server::domain::voice::engine::ProviderCategory::Tts,
                "corrupted"
            )
            .is_err()
    );
    assert_eq!(voice.repo().get_settings().unwrap().tts_model, "valid");
    assert_runtime_persistence_rollback(&voice, &database, &tts, temp.path(), &piper);
}

#[test]
#[ignore = "requires native Piper and Cadu; synthesized fixtures do not validate human accents"]
fn native_kws_accepts_pentelho_with_noise_and_rejects_unrelated_synthesized_phrases() {
    use soundbot_server::domain::voice::{
        engine::{ActivationPolicy, WakeWordDetector},
        kws_native::{EnrolledKeywordTemplate, NativeAcousticKwsDetector, extract_mfcc_frames},
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    let synth = |text: &str| {
        let wav = temp.path().join("fixture.wav");
        let mut child = Command::new(root.join("target/voice-native/install/bin/piper_exe"))
            .arg("--model")
            .arg(root.join("data/models/piper/pt_BR-cadu-medium.onnx"))
            .args(["--noise_scale", "0", "--noise_w", "0"])
            .arg("--output_file")
            .arg(&wav)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{text}\n").as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        parse_wav_to_canonical_16k_mono(&std::fs::read(wav).unwrap())
            .unwrap()
            .0
    };
    let sensitivity = soundbot_server::domain::voice::configuration::VoiceSettings::default()
        .wake_word_sensitivity;
    let positive = synth("Pentelho.");
    let detector = NativeAcousticKwsDetector::with_templates(vec![EnrolledKeywordTemplate {
        name: "pentelho".into(),
        keyword_norm: "pentelho".into(),
        mfcc_frames: extract_mfcc_frames(&positive),
    }]);
    let mut noise_seed = 23u32;
    let noisy: Vec<i16> = positive
        .iter()
        .map(|sample| {
            noise_seed = noise_seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let noise = i16::try_from(noise_seed % 601).unwrap() - 300;
            sample.saturating_add(noise)
        })
        .collect();
    for audio in [&positive, &noisy] {
        assert!(
            detector
                .detect(audio, "Pentelho", sensitivity, ActivationPolicy::Isolated)
                .unwrap()
                .detected
        );
    }
    let command = synth("Pentelho, toque música.");
    let result = detector
        .detect(
            &command,
            "Pentelho",
            sensitivity,
            ActivationPolicy::SinglePhrase,
        )
        .unwrap();
    assert!(result.detected, "leading wake word: {result:?}");
    for phrase in [
        "Bom dia.",
        "Toque música.",
        "Pente de cabelo.",
        "Vermelho.",
        "Toque música, Pentelho.",
    ] {
        let result = detector
            .detect(
                &synth(phrase),
                "Pentelho",
                sensitivity,
                ActivationPolicy::SinglePhrase,
            )
            .unwrap();
        assert!(
            !result.detected,
            "false activation for {phrase}: {result:?}"
        );
    }
}

#[cfg(unix)]
fn assert_runtime_persistence_rollback(
    voice: &soundbot_server::domain::voice::service::VoiceTriggerService,
    database: &soundbot_server::infrastructure::db::Database,
    tts: &soundbot_server::domain::voice::tts::LocalTtsService,
    data_root: &std::path::Path,
    piper: &std::path::Path,
) {
    use soundbot_server::domain::voice::ports::LocalTtsSynthesizer;
    voice
        .switch_active_model(
            data_root,
            soundbot_server::domain::voice::engine::ProviderCategory::Stt,
            "first",
        )
        .unwrap();
    database.with_conn(|connection| {
        connection.execute_batch("CREATE TRIGGER fail_voice_save BEFORE UPDATE ON voice_settings BEGIN SELECT RAISE(FAIL, 'intentional persistence failure'); END;")?;
        Ok(())
    }).unwrap();
    let failure = voice
        .switch_active_model(
            data_root,
            soundbot_server::domain::voice::engine::ProviderCategory::Stt,
            "second",
        )
        .unwrap_err()
        .into_voice_error("vosk", "model_manager", Some("second"), None);
    assert_eq!(failure.code, "persistence_failed");
    assert_eq!(voice.repo().get_settings().unwrap().stt_model, "first");
    assert!(
        voice
            .provider_registry()
            .get_stt("vosk")
            .unwrap()
            .is_model_loaded("first"),
        "persist failure must restore the real Vosk runtime"
    );
    // Replacing a model under the same ID must invalidate its previously successful speech cache.
    let request = soundbot_server::domain::voice::ports::TtsSynthesisRequest {
        text: "Teste.".into(),
        provider: "piper".into(),
        model: "valid".into(),
        voice: "valid".into(),
        speed: 1.0,
        volume: 50,
    };
    tts.synthesize(&request).unwrap();
    std::fs::remove_file(piper.join("valid.onnx")).unwrap();
    std::fs::write(piper.join("valid.onnx"), b"broken replacement").unwrap();
    assert!(
        tts.synthesize(&request).is_err(),
        "cache must not hide a broken replacement"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires native setup and installed Cadu model; run explicitly with --ignored"]
fn commercial_tts_fallback_synthesizes_with_real_local_piper_provider() {
    use soundbot_server::domain::voice::engine::{
        ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState,
        SynthesisRequest, SynthesisResult, TtsProvider, VoiceError,
    };
    use soundbot_server::shared::error::AppError;
    use std::os::unix::fs::symlink;
    use std::sync::Arc;

    struct FailingCommercialTts;
    impl TtsProvider for FailingCommercialTts {
        fn id(&self) -> &'static str {
            "elevenlabs"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                offline: false,
                streaming: false,
                supports_custom_models: false,
                commercial_opt_in: true,
                languages: vec!["pt-BR".to_owned()],
                sample_rates_hz: vec![22_050],
            }
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "elevenlabs".to_owned(),
                display_name: "ElevenLabs".to_owned(),
                category: ProviderCategory::Tts,
                state: ProviderLifecycleState::Configured,
                capabilities: self.capabilities(),
                latency_ms: Some(10),
                detail: None,
                last_error: None,
            }
        }
        fn synthesize(&self, _req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
            Err(VoiceError::recoverable(
                "elevenlabs",
                "simulated commercial 503 outage",
            ))
        }
    }

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let temp = tempfile::tempdir().unwrap();
    let piper_dir = temp.path().join("models/piper");
    std::fs::create_dir_all(&piper_dir).unwrap();
    for suffix in ["onnx", "onnx.json"] {
        let src = root.join(format!("data/models/piper/pt_BR-cadu-medium.{suffix}"));
        assert!(src.is_file(), "Cadu model file required: {}", src.display());
        symlink(&src, piper_dir.join(format!("pt_BR-faber-medium.{suffix}"))).unwrap();
    }

    let database = soundbot_server::infrastructure::db::Database::open_in_memory().unwrap();
    let voice =
        soundbot_server::domain::voice::service::VoiceTriggerService::new(database, temp.path());
    voice
        .provider_registry()
        .register_tts(Arc::new(FailingCommercialTts));

    let mut settings = voice.repo().get_settings().unwrap();
    settings.tts_enabled = true;
    settings.tts_provider = "elevenlabs".to_owned();
    settings.tts_model = "eleven_flash_v2_5".to_owned();
    settings.tts_voice = "21m00Tcm4TlvDq8ikWAM".to_owned();
    settings.tts_fallback_enabled = false;

    let err = voice
        .synthesize_tts_report("Sem fallback.", &settings)
        .unwrap_err();
    let AppError::Voice(diag) = err else {
        panic!("expected voice diagnostic when fallback is disabled");
    };
    assert_eq!(diag.provider, "elevenlabs");

    settings.tts_fallback_enabled = true;
    let (synth, fallback_provider, original) = voice
        .synthesize_tts_report("Fallback real com Piper local.", &settings)
        .expect("commercial failure must fall back to real native Piper provider");
    assert_eq!(fallback_provider, "piper");
    assert_eq!(original.unwrap().provider, "elevenlabs");
    let audio = std::fs::read(&synth.wav_path).expect("real fallback WAV must exist on disk");
    assert!(audio.len() > 44 && &audio[..4] == b"RIFF");
    let (pcm, _) = parse_wav_to_canonical_16k_mono(&audio).unwrap();
    assert!(
        pcm.len() > 4_000,
        "real Piper fallback must synthesize non-empty PCM audio"
    );
}
