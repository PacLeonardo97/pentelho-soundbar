use super::*;

#[test]
fn webrtc_vad_vosk_grammar_wake_word_and_honest_status_work_end_to_end() {
    // 1. WebRTC VAD ignores pure silence and segments speech + trailing silence.
    let mut vad = EarshotVadSegmenter::default();
    let silence = vec![0i16; VOICE_FRAME_SAMPLES_20MS * 10];
    assert_eq!(vad.push_pcm(&silence).len(), 0);

    let speech_pcm = generate_speech_and_silence_pcm();
    let segments = vad.push_pcm(&speech_pcm);
    assert_eq!(segments.len(), 1, "WebRTC VAD must emit 1 speech segment");

    // 2. Grammar builder produces compact restricted grammar with wake word + triggers + [unk].
    let db = Database::open_in_memory().expect("db");
    let recognizer = Arc::new(MockVoskRecognizer::new("pentelho silencio total", 0.92));
    let service_degraded = VoiceTriggerService::with_adapters(
        db.clone(),
        recognizer.clone(),
        Arc::new(MockTts),
        Arc::new(UnavailableAudioDecoder),
    );

    let mut cfg = service_degraded.repo().get_settings().expect("settings");
    cfg.enabled = true;
    cfg.activation_policy = "single_phrase".to_owned();
    service_degraded.repo().save_settings(&cfg).expect("save");

    // Honest status: even with Vosk available, UnavailableAudioDecoder MUST report `degraded`, never `listening`.
    let st = service_degraded.status(true).expect("status");
    assert_eq!(st.state, "degraded");

    let trigger = service_degraded
        .repo()
        .create_trigger(&VoiceTriggerInput {
            name: "Silencio Total".to_owned(),
            description: String::new(),
            phrases: vec!["silêncio total".to_owned()],
            match_type: VoiceMatchType::Contains,
            action: "music.pause".to_owned(),
            parameters: VoiceActionParameters::default(),
            priority: 100,
            cooldown_seconds: 30,
            min_confidence: 0.75,
            require_wake_word: true,
            permissions: vec!["admin".to_owned()],
            response_tts: String::new(),
            enabled: true,
        })
        .expect("create trigger");

    let grammar = build_restricted_grammar(&cfg.wake_word, &[trigger]);
    assert!(grammar.contains(&normalize_text("Pentelho")));
    assert!(grammar.contains(&"silencio total".to_owned()));
    assert_eq!(grammar.last().map(String::as_str), Some("[unk]"));
    assert_eq!(
        build_wake_word_grammar("Pentelho"),
        vec!["pentelho".to_owned(), "[unk]".to_owned()]
    );

    // 3. Full PCM pipeline with restricted grammar default -> wake word + command match + cooldown!
    let service_ready = VoiceTriggerService::with_adapters(
        db,
        recognizer.clone(),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    assert_eq!(
        service_ready.status(true).expect("status").state,
        "listening"
    );

    let frame = VoicePcmFrame {
        speaker_id: 7,
        speaker_uid: Some("uid-7".to_owned()),
        speaker_name: Some("Leonardo".to_owned()),
        speaker_roles: vec!["admin".to_owned()],
        sample_rate: VOICE_SAMPLE_RATE_HZ,
        samples: speech_pcm.clone(),
    };
    let outcomes = service_ready.process_pcm_frame(&frame).expect("process");
    assert!(
        matches!(
            outcomes.as_slice(),
            [LiveVoiceOutcome::WakeWordDetected { .. }, LiveVoiceOutcome::Matched(m)]
                if m.trigger.action == "music.pause"
        ),
        "expected WakeWordDetected then matched music.pause, got {outcomes:?}"
    );
    assert!(
        recognizer.restricted_calls.lock().expect("lock").len() >= 2,
        "restricted mode must call Vosk restricted grammar for wake word and command"
    );
    assert_eq!(*recognizer.free_calls.lock().expect("lock"), 0);

    // Immediate repeat hits cooldown.
    let outcomes2 = service_ready.process_pcm_frame(&frame).expect("process 2");
    assert!(matches!(
        outcomes2.as_slice(),
        [LiveVoiceOutcome::Rejected(
            TriggerRejection::CooldownActive { .. }
        )]
    ));

    // Switch to optional free recognition mode -> invokes `recognize_free` (use speaker 8 to avoid speaker 7's active session cooldown).
    cfg.recognition_mode = VoiceRecognitionMode::Free;
    service_ready.repo().save_settings(&cfg).expect("save free");
    let mut free_frame = frame;
    free_frame.speaker_id = 8;
    free_frame.speaker_uid = Some("uid-8".to_owned());
    let _ = service_ready
        .process_pcm_frame(&free_frame)
        .expect("process free");
    assert_eq!(*recognizer.free_calls.lock().expect("lock"), 1);
}

#[tokio::test]
async fn streamforge_voice_audio_decoder_decodes_real_teamspeak_opus_packets_to_16khz_pcm() {
    use soundbot_server::domain::voice::streamforge_adapter::{
        StreamforgeVoiceAudioDecoder, TS_CODEC_OPUS_VOICE,
    };
    use streamforge_rs::core::CancellationToken;
    use streamforge_rs::ffmpeg::{
        Config as FfmpegConfig, Ffmpeg, opus_stream::Config as OpusStreamConfig,
        pcm_convert::RawPcmInputConfig,
    };

    let ffmpeg = Ffmpeg::new(FfmpegConfig::default()).expect("ffmpeg");
    let cancel = CancellationToken::new();

    // Synthesize 200 ms of 48 kHz mono 440 Hz audio and encode to real Opus packets.
    let mut pcm48 = Vec::with_capacity(9_600 * 2);
    for i in 0..9_600u32 {
        let t = f64::from(i) / 48_000.0;
        #[allow(clippy::cast_possible_truncation)]
        let sample = ((2.0 * PI * 440.0 * t).sin() * 18_000.0).round() as i16;
        pcm48.extend_from_slice(&sample.to_le_bytes());
    }

    let opus_packets = ffmpeg
        .encode_raw_pcm_to_opus(
            &pcm48,
            RawPcmInputConfig {
                sample_rate: 48_000,
                channels: 1,
                ..Default::default()
            },
            OpusStreamConfig {
                channels: 1,
                ..Default::default()
            },
            &cancel,
        )
        .await
        .expect("encode opus");
    assert_ne!(opus_packets.len(), 0);

    let decoder = StreamforgeVoiceAudioDecoder::new();
    assert!(decoder.is_available());

    let first_packet = opus_packets[0].clone();
    let mut decoded_samples = Vec::new();
    for opus_payload in opus_packets {
        let pkt = RawTeamspeakVoicePacket {
            received_at: std::time::Instant::now(),
            client_id: 42,
            codec: TS_CODEC_OPUS_VOICE,
            opus_payload,
        };
        if let Some(chunk) = decoder.ingest_packet(&pkt).await.expect("ingest") {
            decoded_samples.extend(chunk);
        }
    }
    // Send TeamSpeak end-of-speech marker (empty Opus payload) to flush remaining packets.
    if let Some(tail) = decoder
        .ingest_packet(&RawTeamspeakVoicePacket {
            received_at: std::time::Instant::now(),
            client_id: 42,
            codec: TS_CODEC_OPUS_VOICE,
            opus_payload: Vec::new(),
        })
        .await
        .expect("flush")
    {
        decoded_samples.extend(tail);
    }

    assert!(
        decoded_samples.len() >= 2_400,
        "expected ~3200 samples at 16 kHz mono, got {}",
        decoded_samples.len()
    );
    let peak = decoded_samples
        .iter()
        .map(|s| s.unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(
        peak > 1_000,
        "decoded 16 kHz PCM must preserve audio energy"
    );
    let old = RawTeamspeakVoicePacket {
        received_at: std::time::Instant::now(),
        client_id: 43,
        codec: TS_CODEC_OPUS_VOICE,
        opus_payload: first_packet,
    };
    assert!(decoder.ingest_packet(&old).await.unwrap().is_none());
    decoder.reset();
    assert!(
        decoder.ingest_packet(&old).await.unwrap().is_none(),
        "packets captured before reset must not re-enter recognition"
    );
    assert!(
        decoder
            .ingest_packet(&RawTeamspeakVoicePacket {
                received_at: std::time::Instant::now(),
                client_id: 43,
                codec: TS_CODEC_OPUS_VOICE,
                opus_payload: Vec::new()
            })
            .await
            .unwrap()
            .is_none(),
        "pre-acknowledgement decoder buffers must be discarded"
    );
}

#[tokio::test]
async fn fresh_database_seeds_all_supported_voice_trigger_actions() {
    use soundbot_server::domain::voice::actions::{ActionRegistry, SUPPORTED_VOICE_ACTIONS};

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    let (status, _, triggers_json) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let triggers = state.voice.repo().list_triggers().expect("list triggers");
    assert_eq!(
        triggers_json.as_array().map(Vec::len),
        Some(SUPPORTED_VOICE_ACTIONS.len())
    );

    // Every supported action must have a seeded trigger that passes ActionRegistry validation.
    for action in SUPPORTED_VOICE_ACTIONS {
        let seeded = triggers
            .iter()
            .find(|t| t.action == *action)
            .unwrap_or_else(|| panic!("missing seeded voice trigger for action '{action}'"));
        let as_input = VoiceTriggerInput {
            name: seeded.name.clone(),
            description: seeded.description.clone(),
            phrases: seeded.phrases.clone(),
            match_type: seeded.match_type,
            action: seeded.action.clone(),
            parameters: seeded.parameters.clone(),
            priority: seeded.priority,
            cooldown_seconds: seeded.cooldown_seconds,
            min_confidence: seeded.min_confidence,
            require_wake_word: seeded.require_wake_word,
            permissions: seeded.permissions.clone(),
            response_tts: seeded.response_tts.clone(),
            enabled: seeded.enabled,
        };
        ActionRegistry::validate_trigger_input(&as_input)
            .unwrap_or_else(|err| panic!("seeded trigger '{action}' invalid: {err}"));

        // Server-specific triggers start disabled; generic actions start enabled.
        if matches!(*action, "sound.play" | "bot.move") {
            assert!(!seeded.enabled, "'{action}' seed should start disabled");
        } else {
            assert!(seeded.enabled, "'{action}' seed should start enabled");
        }
    }
}

#[tokio::test]
async fn restricted_mode_falls_back_to_free_for_pattern_query_and_flushes_on_end_of_speech() {
    struct PatternFallbackMockRecognizer;

    impl SpeechRecognizer for PatternFallbackMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            // Wake-word pass has only [wake_word, "[unk]"]; command pass has full trigger grammar.
            let text = if grammar.len() <= 2 {
                "pentelho".to_owned()
            } else {
                "pentelho toca a musica [unk]".to_owned()
            };
            Ok(RecognitionHypothesis {
                text,
                confidence: 0.91,
                latency_ms: 8,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: "pentelho toca a musica daft punk".to_owned(),
                confidence: 0.89,
                latency_ms: 14,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(8),
                error: None,
            }
        }
    }

    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(PatternFallbackMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut settings = svc.repo().get_settings().expect("settings");
    settings.enabled = true;
    settings.activation_policy = "single_phrase".to_owned();
    svc.repo().save_settings(&settings).expect("save settings");

    // Feed speech PCM WITHOUT trailing silence (simulating TeamSpeak stopping UDP packets on release).
    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let buffering = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 7,
            speaker_uid: Some("uid-7".to_owned()),
            speaker_name: Some("Pacheco".to_owned()),
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process_pcm_frame");
    assert_eq!(buffering, vec![LiveVoiceOutcome::Buffering]);

    // End-of-speech marker flushes the speaker's VAD buffer and triggers restricted -> free fallback.
    let flushed = svc
        .flush_speaker_utterance(
            7,
            Some("uid-7".to_owned()),
            Some("Pacheco".to_owned()),
            vec!["todos".to_owned()],
        )
        .expect("flush_speaker_utterance");

    // Wake word + command emits WakeWordDetected first (for "Como posso ajudar?"), then Matched.
    assert!(
        matches!(
            flushed.first(),
            Some(LiveVoiceOutcome::WakeWordDetected { .. })
        ),
        "expected WakeWordDetected before Matched, got {flushed:?}"
    );
    let matched = flushed
        .into_iter()
        .find_map(|o| match o {
            LiveVoiceOutcome::Matched(m) => Some(m),
            _ => None,
        })
        .expect("expected music.play trigger match after end-of-speech flush");

    assert_eq!(matched.trigger.action, "music.play");
    assert_eq!(matched.parameters.query.as_deref(), Some("daft punk"));
}

#[tokio::test]
async fn empty_utterances_are_never_persisted_in_voice_or_unified_history() {
    struct EmptyMockRecognizer;

    impl SpeechRecognizer for EmptyMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            _grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: String::new(),
                confidence: 0.0,
                latency_ms: 4,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: String::new(),
                confidence: 0.0,
                latency_ms: 4,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Empty Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(4),
                error: None,
            }
        }
    }

    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db.clone(),
        Arc::new(EmptyMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut settings = svc.repo().get_settings().expect("settings");
    settings.enabled = true;
    settings.activation_policy = "single_phrase".to_owned();
    svc.repo().save_settings(&settings).expect("save settings");

    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let _ = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 9,
            speaker_uid: None,
            speaker_name: None,
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process_pcm_frame");

    let outcomes = svc
        .flush_speaker_utterance(9, None, None, vec!["todos".to_owned()])
        .expect("flush");
    assert_eq!(
        outcomes,
        vec![LiveVoiceOutcome::Rejected(
            TriggerRejection::WakeWordMissing
        )]
    );

    let unified_hist_count: i64 = db
        .with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM history WHERE category = 'voice'",
                [],
                |r| r.get(0),
            )
        })
        .expect("count unified voice history");

    assert_eq!(
        unified_hist_count, 0,
        "fala_vazia must not be inserted into unified history"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn registry_and_orchestrator_drive_live_pipeline_with_stale_audio_rejection() {
    use soundbot_server::domain::voice::engine::{
        ActivationPolicy, AudioFormat, KwsDetection, ProviderCapabilities, ProviderCategory,
        ProviderHealth, ProviderLifecycleState, SttProvider, SynthesisRequest, SynthesisResult,
        TranscriptionRequest, TranscriptionResult, TtsProvider, VoiceError, VoiceSessionState,
        WakeWordDetector,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_caps() -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: false,
            offline: true,
            supports_custom_models: false,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    struct CustomKws {
        calls: Arc<AtomicUsize>,
    }
    impl WakeWordDetector for CustomKws {
        fn id(&self) -> &'static str {
            "vosk_kws"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            test_caps()
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "vosk_kws".to_owned(),
                display_name: "Custom KWS".to_owned(),
                category: ProviderCategory::Kws,
                state: ProviderLifecycleState::Operational,
                capabilities: self.capabilities(),
                latency_ms: Some(1),
                detail: None,
                last_error: None,
            }
        }
        fn detect(
            &self,
            _pcm_16k_mono: &[i16],
            _wake_word: &str,
            _sensitivity: f64,
            _policy: ActivationPolicy,
        ) -> Result<KwsDetection, VoiceError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(KwsDetection {
                detected: true,
                provider_id: "vosk_kws".to_owned(),
                wake_word: "pentelho".to_owned(),
                score: Some(0.97),
                latency_ms: 1,
                trailing_command_text: None,
            })
        }
        fn reset(&self) {}
    }

    struct CustomStt {
        calls: Arc<AtomicUsize>,
    }
    impl SttProvider for CustomStt {
        fn id(&self) -> &'static str {
            "whisper"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            test_caps()
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "whisper".to_owned(),
                display_name: "Custom STT".to_owned(),
                category: ProviderCategory::Stt,
                state: ProviderLifecycleState::Operational,
                capabilities: self.capabilities(),
                latency_ms: Some(2),
                detail: None,
                last_error: None,
            }
        }
        fn transcribe(
            &self,
            _req: &TranscriptionRequest,
        ) -> Result<TranscriptionResult, VoiceError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(TranscriptionResult {
                text: "pausar música".to_owned(),
                confidence: Some(0.95),
                language_detected: Some("pt".to_owned()),
                latency_ms: 2,
                provider_id: "whisper".to_owned(),
            })
        }
    }

    struct CustomTts {
        calls: Arc<AtomicUsize>,
    }
    impl TtsProvider for CustomTts {
        fn id(&self) -> &'static str {
            "piper"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            test_caps()
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "piper".to_owned(),
                display_name: "Custom TTS".to_owned(),
                category: ProviderCategory::Tts,
                state: ProviderLifecycleState::Operational,
                capabilities: self.capabilities(),
                latency_ms: Some(3),
                detail: None,
                last_error: None,
            }
        }
        fn synthesize(&self, _req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(SynthesisResult {
                provider_id: "piper".to_owned(),
                wav_path: std::path::PathBuf::from("/tmp/custom-tts.wav"),
                format: AudioFormat {
                    sample_rate_hz: 22_050,
                    channels: 1,
                    bits_per_sample: 16,
                },
                latency_ms: 3,
                cache_hit: false,
            })
        }
    }

    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(MockVoskRecognizer::new("", 0.0)),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );

    let kws_calls = Arc::new(AtomicUsize::new(0));
    let stt_calls = Arc::new(AtomicUsize::new(0));
    let tts_calls = Arc::new(AtomicUsize::new(0));
    svc.provider_registry().register_kws(Arc::new(CustomKws {
        calls: kws_calls.clone(),
    }));
    svc.provider_registry().register_stt(Arc::new(CustomStt {
        calls: stt_calls.clone(),
    }));
    svc.provider_registry().register_tts(Arc::new(CustomTts {
        calls: tts_calls.clone(),
    }));

    let mut cfg = svc.repo().get_settings().expect("settings");
    cfg.enabled = true;
    cfg.activation_policy = "isolated".to_owned();
    cfg.wake_word_provider = "vosk".to_owned();
    cfg.stt_provider = "whisper".to_owned();
    cfg.tts_provider = "piper".to_owned();
    svc.repo().save_settings(&cfg).expect("save settings");

    let speech_pcm = generate_speech_and_silence_pcm();

    // 1. Isolated wake word: invokes CustomKws, transitions Orchestrator to Acknowledging, does NOT call STT yet.
    let wake_outcomes = svc
        .evaluate_segmented_utterance_at(
            42,
            Some("uid-42".to_owned()),
            Some("Tester".to_owned()),
            vec!["todos".to_owned()],
            &speech_pcm,
            std::time::Instant::now(),
        )
        .expect("wake utterance");
    assert!(matches!(
        wake_outcomes.as_slice(),
        [LiveVoiceOutcome::WakeWordDetected { .. }]
    ));
    assert_eq!(kws_calls.load(Ordering::SeqCst), 1);
    assert_eq!(stt_calls.load(Ordering::SeqCst), 0);
    let sessions = svc.active_sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].state, VoiceSessionState::Acknowledging);

    // 2. Capture stale timestamp BEFORE acknowledgement finishes, then open listening window.
    let stale_captured_at = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(5));
    svc.on_acknowledgement_finished(42, Some("uid-42"), 10);
    let sessions_listening = svc.active_sessions();
    assert_eq!(
        sessions_listening[0].state,
        VoiceSessionState::ListeningCommand
    );

    // 3. Stale utterance captured before listening window opened MUST be discarded without calling STT.
    let stale_outcomes = svc
        .evaluate_segmented_utterance_at(
            42,
            Some("uid-42".to_owned()),
            Some("Tester".to_owned()),
            vec!["todos".to_owned()],
            &speech_pcm,
            stale_captured_at,
        )
        .expect("stale utterance");
    assert_eq!(stale_outcomes.len(), 0);
    assert_eq!(stt_calls.load(Ordering::SeqCst), 0);

    // 4. Fresh utterance captured AFTER listening window opened invokes CustomStt and matches music.pause.
    let fresh_outcomes = svc
        .evaluate_segmented_utterance_at(
            42,
            Some("uid-42".to_owned()),
            Some("Tester".to_owned()),
            vec!["todos".to_owned()],
            &speech_pcm,
            std::time::Instant::now(),
        )
        .expect("fresh utterance");
    assert!(matches!(
        fresh_outcomes.as_slice(),
        [LiveVoiceOutcome::Matched(m)] if m.trigger.action == "music.pause"
    ));
    assert_eq!(stt_calls.load(Ordering::SeqCst), 1);

    // 5. TTS synthesis routes through CustomTts registered in VoiceProviderRegistry.
    let tts_res = svc
        .synthesize_tts_with_fallback("Pausando a música.", &cfg)
        .expect("custom tts");
    assert_eq!(
        tts_res.wav_path,
        std::path::PathBuf::from("/tmp/custom-tts.wav")
    );
    assert_eq!(tts_calls.load(Ordering::SeqCst), 1);
}
