use super::*;

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn unrecognized_command_after_wake_word_emits_configurable_fallback_and_models_endpoint_works()
 {
    struct UnrecognizedMockRecognizer;

    impl SpeechRecognizer for UnrecognizedMockRecognizer {
        fn recognize_restricted(
            &self,
            _pcm_16k_mono: &[i16],
            grammar: &[String],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            let text = if grammar.len() <= 2 {
                "pentelho".to_owned()
            } else {
                "pentelho comando inexistente".to_owned()
            };
            Ok(RecognitionHypothesis {
                text,
                confidence: 0.90,
                latency_ms: 5,
            })
        }

        fn recognize_free(
            &self,
            _pcm_16k_mono: &[i16],
        ) -> soundbot_server::shared::error::AppResult<RecognitionHypothesis> {
            Ok(RecognitionHypothesis {
                text: "pentelho comando inexistente".to_owned(),
                confidence: 0.90,
                latency_ms: 5,
            })
        }

        fn probe(&self) -> VoiceProvider {
            VoiceProvider {
                id: "vosk".to_owned(),
                name: "Vosk Unrecognized Mock".to_owned(),
                kind: "stt".to_owned(),
                available: true,
                latency_ms: Some(5),
                error: None,
            }
        }
    }

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Default unrecognizedResponseTts is "não entendi".
    let (status, _, settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["unrecognizedResponseTts"], json!("não entendi"));

    // GET /api/voice-triggers/models lists curated Vosk, Piper, and eSpeak NG models.
    let (status, _, models_json) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let models = models_json.as_array().expect("models array");
    assert!(
        models
            .iter()
            .any(|m| m["provider"] == "vosk" && m["id"] == "vosk-model-small-pt-0.3")
    );
    assert!(
        models
            .iter()
            .any(|m| m["provider"] == "piper" && m["id"] == "pt_BR-faber-medium")
    );

    // Unrecognized command after wake word emits SpeakFallback with configured phrase.
    let db = Database::open_in_memory().expect("db");
    let svc = VoiceTriggerService::with_adapters(
        db,
        Arc::new(UnrecognizedMockRecognizer),
        Arc::new(MockTts),
        Arc::new(MockReadyDecoder),
    );
    let mut cfg = svc.repo().get_settings().expect("settings");
    cfg.enabled = true;
    cfg.activation_policy = "single_phrase".to_owned();
    svc.repo().save_settings(&cfg).expect("save");

    #[allow(clippy::cast_possible_truncation)]
    let speech_pcm: Vec<i16> = (0..(320 * 20))
        .map(|i| {
            let t = f64::from(i) / 16_000.0;
            (f64::sin(2.0 * std::f64::consts::PI * 300.0 * t) * 14_000.0) as i16
        })
        .collect();
    let _ = svc
        .process_pcm_frame(&VoicePcmFrame {
            speaker_id: 11,
            speaker_uid: None,
            speaker_name: None,
            speaker_roles: vec!["todos".to_owned()],
            sample_rate: 16_000,
            samples: speech_pcm,
        })
        .expect("process");
    let outcomes = svc
        .flush_speaker_utterance(11, None, None, vec!["todos".to_owned()])
        .expect("flush");
    assert!(
        outcomes.iter().any(|o| matches!(
            o,
            LiveVoiceOutcome::SpeakFallback { text } if text == "não entendi"
        )),
        "expected SpeakFallback('não entendi'), got {outcomes:?}"
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage1_all_11_seeded_templates_and_migration_015_preserve_user_customizations() {
    use soundbot_server::domain::voice::templates::default_template_for_action;

    let (state, _dir) = test_state();
    let triggers = state.voice.repo().list_triggers().expect("list triggers");
    assert_eq!(triggers.len(), 11);

    for trigger in &triggers {
        let expected = default_template_for_action(&trigger.action);
        assert_eq!(
            trigger.response_tts, expected,
            "seeded trigger '{}' ({}) must have canonical Stage 1 confirmation template",
            trigger.id, trigger.action
        );
        if matches!(trigger.action.as_str(), "sound.play" | "bot.move") {
            assert!(
                !trigger.enabled,
                "example trigger '{}' must stay disabled after migration 015",
                trigger.id
            );
        }
    }

    // Verify consolidated 001_initial.sql baseline preserves user-customized response_tts on re-application.
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE voice_triggers SET response_tts = 'Minha resposta customizada {query}' \
                 WHERE id = 'seed-voice-music-play'",
                [],
            )?;
            conn.execute_batch(include_str!("../../migrations/001_initial.sql"))?;
            Ok(())
        })
        .expect("re-apply consolidated baseline");

    let after = state
        .voice
        .repo()
        .list_triggers()
        .expect("list after")
        .into_iter()
        .find(|t| t.id == "seed-voice-music-play")
        .expect("seed-voice-music-play");
    assert_eq!(after.response_tts, "Minha resposta customizada {query}");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn stage1_prepare_resolves_providers_dynamic_volume_sound_and_real_track_history() {
    use soundbot_server::domain::voice::actions::{ActionDispatcher, spoken_error_for_action};
    use soundbot_server::infrastructure::repositories::music::{MusicRepository, NewMusicTrack};

    let (state, _dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;

    // Seed tracks across YouTube, YouTube Music, and Spotify in local cache.
    let music_repo = MusicRepository::new(state.db.clone());
    music_repo
        .save_track(&NewMusicTrack {
            provider: "youtube_music".to_owned(),
            provider_id: "ytm-queen-1".to_owned(),
            title: "Bohemian Rhapsody (Remastered)".to_owned(),
            artist: Some("Queen".to_owned()),
            album: None,
            duration_ms: Some(354_000),
            thumbnail: None,
            url: "https://music.youtube.com/watch?v=fJ9rUzIMcZQ".to_owned(),
            playable: true,
        })
        .expect("save ytm track");
    music_repo
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "yt-daft-1".to_owned(),
            title: "Daft Punk - Get Lucky".to_owned(),
            artist: Some("Daft Punk".to_owned()),
            album: None,
            duration_ms: Some(248_000),
            thumbnail: None,
            url: "https://www.youtube.com/watch?v=5NV6Rdv1a3I".to_owned(),
            playable: true,
        })
        .expect("save yt track");

    // 1. YouTube Music enabled -> announces "YouTube Music" and records real track title in history phrase.
    let voice_settings = state.voice.repo().get_settings().expect("voice settings");
    let prepared_ytm = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Queen Bohemian Rhapsody".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        Some("Leonardo".to_owned()),
    )
    .await
    .expect("prepare ytm");
    assert_eq!(
        prepared_ytm.render_confirmation("Tocando no {provider} a música {query}."),
        Some("Tocando no YouTube Music a música Queen Bohemian Rhapsody.".to_owned())
    );
    assert_eq!(
        prepared_ytm.history_phrase("tocar música {query}"),
        "tocar música Bohemian Rhapsody (Remastered)"
    );

    // 2. YouTube track resolved when query matches YouTube track -> announces "YouTube".
    let prepared_yt = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Daft Punk".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        Some("Leonardo".to_owned()),
    )
    .await
    .expect("prepare yt");
    assert_eq!(
        prepared_yt.render_confirmation("Tocando no {provider} a música {query}."),
        Some("Tocando no YouTube a música Daft Punk.".to_owned())
    );
    assert_eq!(
        prepared_yt.history_phrase("tocar música {query}"),
        "tocar música Daft Punk - Get Lucky"
    );

    // 3. Disabled music providers -> explicit error without enabling disabled providers.
    let mut app_cfg = state.settings.application();
    app_cfg.youtube_enabled = false;
    app_cfg.youtube_music_enabled = false;
    app_cfg.spotify_enabled = false;
    state
        .settings
        .update_application(app_cfg)
        .expect("disable providers");
    let err = ActionDispatcher::prepare(
        &state,
        "music.play",
        &VoiceActionParameters {
            query: Some("Queen".to_owned()),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect_err("must fail when all music providers are disabled");
    assert_eq!(
        spoken_error_for_action("music.play", &err),
        "Não consegui reproduzir a música."
    );

    // 4. Dynamic volume (both digits and Portuguese words) overrides fixed seed fallback 50.
    let mut settings = state.voice.repo().get_settings().expect("settings");
    settings.enabled = true;
    state.voice.repo().save_settings(&settings).expect("save");
    let sim_digits = state
        .voice
        .simulate_text(
            "Pentelho, coloca o volume em 35",
            true,
            vec!["todos".to_owned()],
        )
        .expect("sim digits");
    assert!(sim_digits.recognized);
    assert_eq!(sim_digits.parameters.volume, Some(35));

    let sim_words = state
        .voice
        .simulate_text(
            "Pentelho, coloca o volume em trinta e cinco",
            true,
            vec!["todos".to_owned()],
        )
        .expect("sim words");
    assert!(sim_words.recognized);
    assert_eq!(sim_words.parameters.volume, Some(35));

    let prepared_vol = ActionDispatcher::prepare(
        &state,
        "playback.volume",
        &sim_words.parameters,
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect("prepare volume");
    assert_eq!(
        prepared_vol.render_confirmation("Ajustando o volume para {volume} por cento."),
        Some("Ajustando o volume para 35 por cento.".to_owned())
    );
    ActionDispatcher::execute(&state, &prepared_vol, &voice_settings)
        .await
        .expect("execute volume");
    assert_eq!(state.playback.status().volume, 35);

    // 5. Soundboard name resolution.
    let sound = SoundboardRepository::new(state.db.clone())
        .insert_sound(&NewSound {
            name: "Buzina".to_owned(),
            original_filename: "buzina.wav".to_owned(),
            stored_filename: "buzina.wav".to_owned(),
            file_path: "buzina.wav".to_owned(),
            mime_type: "audio/wav".to_owned(),
            size_bytes: 512,
            duration_ms: 400,
            volume: 80,
        })
        .expect("insert sound");
    let prepared_sound = ActionDispatcher::prepare(
        &state,
        "sound.play",
        &VoiceActionParameters {
            sound_id: Some(sound.id),
            ..Default::default()
        },
        &voice_settings,
        "uid-1",
        None,
    )
    .await
    .expect("prepare sound");
    assert_eq!(
        prepared_sound.render_confirmation("Reproduzindo o som {soundName}."),
        Some("Reproduzindo o som Buzina.".to_owned())
    );

    // 6. Templates metadata and TTS preview HTTP endpoints.
    let (status, _, specs) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/templates",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(specs.as_array().map(Vec::len), Some(11));

    let (status, _, preview) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/tts/preview",
        Some(&cookie),
        Some(json!({
            "action": "music.play",
            "template": "Tocando no {provider} a música {query}.",
            "speak": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        preview["renderedText"],
        json!("Tocando no YouTube Music a música Queen Bohemian Rhapsody.")
    );
    assert_eq!(preview["spoken"], json!(false));
}

#[tokio::test]
async fn stage1_strict_tts_before_action_ordering_and_tts_failure_fallback() {
    use soundbot_server::domain::voice::service::run_confirmed_action;
    use soundbot_server::shared::error::AppError;

    // 1. TTS must finish completely BEFORE action starts.
    let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let ev_speak = Arc::clone(&events);
    let ev_exec = Arc::clone(&events);

    let out = run_confirmed_action(
        Some("Pausando a música."),
        move |_text| {
            let ev = Arc::clone(&ev_speak);
            async move {
                ev.lock().expect("lock").push("tts_start");
                tokio::task::yield_now().await;
                ev.lock().expect("lock").push("tts_end");
                Ok(())
            }
        },
        move || {
            let ev = Arc::clone(&ev_exec);
            async move {
                ev.lock().expect("lock").push("action_start");
                ev.lock().expect("lock").push("action_end");
                Ok("ok")
            }
        },
    )
    .await
    .expect("run_confirmed_action");
    assert_eq!(out, "ok");
    assert_eq!(
        *events.lock().expect("lock"),
        vec!["tts_start", "tts_end", "action_start", "action_end"]
    );

    // 2. When TTS fails, fallback policy still executes the action exactly once.
    let exec_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let exec_count_c = Arc::clone(&exec_count);
    let res = run_confirmed_action(
        Some("Pausando a música."),
        |_| async { Err(AppError::service_unavailable("tts offline")) },
        move || {
            let c = Arc::clone(&exec_count_c);
            async move {
                c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("executed_despite_tts_error")
            }
        },
    )
    .await
    .expect("fallback execution");
    assert_eq!(res, "executed_despite_tts_error");
    assert_eq!(exec_count.load(std::sync::atomic::Ordering::SeqCst), 1);

    // 3. When TTS is disabled (None), speak is never called and action runs directly.
    let speak_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let speak_called_c = Arc::clone(&speak_called);
    let res2 = run_confirmed_action(
        None,
        move |_| {
            let flag = Arc::clone(&speak_called_c);
            async move {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
        },
        || async { Ok("direct") },
    )
    .await
    .expect("direct execution");
    assert_eq!(res2, "direct");
    assert!(!speak_called.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn voice_trigger_executions_mirror_into_unified_history_entries() {
    let (state, _dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;

    let (_, _, mut settings) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/settings",
        Some(&cookie),
        None,
    )
    .await;
    settings["enabled"] = json!(true);
    let (status, _, _) = send_json(
        &app,
        Method::PATCH,
        "/api/voice-triggers/settings",
        Some(&cookie),
        Some(settings),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Trigger 1: matches seeded "Tocar música" pattern.
    let (status, _, sim_ok) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "Pentelho, toca a música Daft Punk", "dryRun": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sim_ok["recognized"], json!(true));
    assert_eq!(sim_ok["parameters"]["query"], json!("daft punk"));

    // Trigger 2: unmatched private conversation must NOT leak raw text into unified history.
    let (status, _, sim_miss) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/simulate",
        Some(&cookie),
        Some(json!({ "text": "segredo super confidencial", "dryRun": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sim_miss["recognized"], json!(false));

    // Unified GET /api/history?kind=voice returns both mirrored voice trigger entries.
    let (status, _, unified) = send_json(
        &app,
        Method::GET,
        "/api/history?kind=voice&page=1&limit=20",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = unified["data"].as_array().expect("history data array");
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|e| e["kind"] == "voice"));
    assert!(items.iter().any(|e| {
        e["title"] == "Tocar música"
            && e["status"] == "simulated"
            && e["action"] == "music.play"
            && e["metadata"]["phrase_matched"] == "toca a música {query}"
    }));
    let serialized = serde_json::to_string(&unified).expect("serialize");
    assert!(
        !serialized.contains("segredo super confidencial"),
        "unified history must never store raw speech text"
    );
}
