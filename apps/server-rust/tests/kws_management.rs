use axum::http::{Method, StatusCode};
use base64::Engine as _;
use serde_json::{Value, json};
use soundbot_server::app::build_router;
use soundbot_server::domain::voice::engine::parse_wav_to_canonical_16k_mono;
use soundbot_server::domain::voice::kws_native::keyword_from_template_id;

#[path = "voice_triggers/http_support.rs"]
mod http_support;
use http_support::{login_as, send_json, test_state};

fn wav(rate: u32, channels: u16, seconds: u32, frequency: f64) -> Vec<u8> {
    let mut pcm = Vec::new();
    for i in 0..rate * seconds {
        let t = f64::from(i) / f64::from(rate);
        #[allow(clippy::cast_possible_truncation)]
        let sample = ((2.0 * std::f64::consts::PI * frequency * t).sin() * 12_000.0) as i16;
        for _ in 0..channels {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let length = u32::try_from(pcm.len()).unwrap();
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(36 + length).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

#[test]
fn kws_keyword_naming_preserves_legacy_and_normalizes_phrases() {
    assert_eq!(keyword_from_template_id("pentelho_1.wav"), "pentelho");
    assert_eq!(keyword_from_template_id("pentelho-sample.wav"), "pentelho");
    assert_eq!(
        keyword_from_template_id("ola_pentelho__123.wav"),
        "ola pentelho"
    );
}

#[tokio::test]
async fn kws_enrollment_normalizes_lists_previews_hot_reloads_recognizes_and_deletes() {
    let (state, dir) = test_state();
    let app = build_router(state.clone());
    let cookie = login_as(&app, "admin", "secret123").await;
    let mut ids = Vec::new();
    // The first input exceeds Axum's default 2 MiB JSON limit.
    for (rate, seconds, frequency) in [(96_000, 6, 400.0), (48_000, 1, 1800.0)] {
        let input = wav(rate, 2, seconds, frequency);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&input);
        let (status, _, body) = send_json(
            &app,
            Method::POST,
            "/api/voice-triggers/models/import-kws",
            Some(&cookie),
            Some(json!({
                "filename": "recording.wav", "wakeWord": "Olá Pentelho", "dataBase64": encoded,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = body["id"].as_str().unwrap().to_owned();
        assert!(id.starts_with("ola_pentelho__"));
        let stored = std::fs::read(dir.path().join("models/kws").join(&id)).unwrap();
        let (_, format) = parse_wav_to_canonical_16k_mono(&stored).unwrap();
        assert_eq!(format.sample_rate_hz, 16_000);
        assert_eq!(format.channels, 1);
        assert_eq!(format.bits_per_sample, 16);
        let uri = format!("/api/voice-triggers/models/native_kws/{id}");
        let (status, _, preview) = send_json(&app, Method::GET, &uri, Some(&cookie), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(preview["audioBase64"].as_str().unwrap())
                .unwrap(),
            stored
        );
        ids.push(id);
    }
    assert_ne!(ids[0], ids[1]);
    let (status, _, list) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list.as_array()
            .unwrap()
            .iter()
            .filter(|model| model["provider"] == "native_kws")
            .count(),
        2
    );
    let switch = json!({ "category": "kws", "modelId": ids[0] });
    let (status, _, body) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/models/switch",
        Some(&cookie),
        Some(switch),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        state.voice.repo().get_settings().unwrap().wake_word,
        "ola pentelho"
    );
    let silence = base64::engine::general_purpose::STANDARD.encode(wav(16_000, 1, 1, 0.0));
    let (status, _, result) = send_json(
        &app,
        Method::POST,
        "/api/voice-triggers/engine/kws/test",
        Some(&cookie),
        Some(json!({ "audioBase64": silence })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["providerId"], "native_kws");
    assert_eq!(result["detected"], false);
    // Both samples remain usable after activating one of the word's sample IDs.
    for frequency in [400.0, 1800.0] {
        let input = base64::engine::general_purpose::STANDARD.encode(wav(16_000, 1, 1, frequency));
        let (status, _, result) = send_json(&app, Method::POST, "/api/voice-triggers/engine/kws/test", Some(&cookie), Some(json!({
            "audioBase64": input, "provider": "native_kws", "wakeWord": "Olá Pentelho", "sensitivity": 0.7,
        }))).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result["detected"], true, "{result}");
    }
    let active_uri = format!("/api/voice-triggers/models/native_kws/{}", ids[0]);
    let (status, _, _) = send_json(&app, Method::DELETE, &active_uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let uri = format!("/api/voice-triggers/models/native_kws/{}", ids[1]);
    let (status, _, _) = send_json(&app, Method::DELETE, &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!dir.path().join("models/kws").join(&ids[1]).exists());
    let (status, _, _) = send_json(&app, Method::GET, &uri, Some(&cookie), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn kws_enrollment_rejects_invalid_unsafe_silent_and_unauthenticated_requests() {
    let (state, dir) = test_state();
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;
    for payload in [
        json!({ "filename": "../escape.wav", "dataBase64": "aW52YWxpZA==" }),
        json!({ "filename": "bad.wav", "wakeWord": "", "dataBase64": "aW52YWxpZA==" }),
        json!({ "filename": "bad.wav", "wakeWord": "Pentelho", "dataBase64": "not-base64" }),
        json!({ "filename": "silence.wav", "wakeWord": "Pentelho", "dataBase64": base64::engine::general_purpose::STANDARD.encode(wav(16_000, 1, 1, 0.0)) }),
    ] {
        let (status, _, body) = send_json(
            &app,
            Method::POST,
            "/api/voice-triggers/models/import-kws",
            Some(&cookie),
            Some(payload),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    for uri in [
        "/api/voice-triggers/models",
        "/api/voice-triggers/models/native_kws/pentelho.wav",
    ] {
        let (status, _, _) = send_json(&app, Method::GET, uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    assert!(!dir.path().join("models/kws").exists());
    std::fs::create_dir_all(dir.path().join("models/kws")).unwrap();
    std::fs::write(dir.path().join("models/kws/corrupt.wav"), b"bad").unwrap();
    let (_, _, models) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models",
        Some(&cookie),
        None,
    )
    .await;
    let corrupt = models
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "corrupt.wav")
        .unwrap();
    assert!(corrupt["validationError"].is_string(), "{corrupt}");
    assert_eq!(corrupt["active"], Value::Bool(false));
}

#[test]
fn kws_import_normalizes_common_wav_depths_and_rejects_truncated_frames() {
    use soundbot_server::domain::voice::models::import_kws_model_bytes;
    let dir = tempfile::tempdir().unwrap();
    for (encoding, bits) in [(1_u16, 8_u16), (1, 24), (1, 32), (3, 32)] {
        let reference = wav(16_000, 1, 1, 600.0);
        let mut data = Vec::new();
        for bytes in reference[44..].as_chunks::<2>().0 {
            let value = i16::from_le_bytes([bytes[0], bytes[1]]);
            match (encoding, bits) {
                (1, 8) => data.push(value.to_le_bytes()[1].wrapping_add(128)),
                (1, 24) => data.extend_from_slice(&[0, bytes[0], bytes[1]]),
                (1, 32) => data.extend_from_slice(&[0, 0, bytes[0], bytes[1]]),
                _ => data.extend_from_slice(&(f32::from(value) / 32768.0).to_le_bytes()),
            }
        }
        let mut source = reference[..44].to_vec();
        source[4..8].copy_from_slice(&(36 + u32::try_from(data.len()).unwrap()).to_le_bytes());
        source[20..22].copy_from_slice(&encoding.to_le_bytes());
        source[28..32].copy_from_slice(&(16_000 * u32::from(bits / 8)).to_le_bytes());
        source[32..34].copy_from_slice(&(bits / 8).to_le_bytes());
        source[34..36].copy_from_slice(&bits.to_le_bytes());
        source[40..44].copy_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        source.extend_from_slice(&data);
        let id = format!("pentelho_{encoding}_{bits}.wav");
        import_kws_model_bytes(dir.path(), &id, &source).unwrap();
        let saved = std::fs::read(dir.path().join("models/kws").join(&id)).unwrap();
        let (pcm, format) = parse_wav_to_canonical_16k_mono(&saved).unwrap();
        assert_eq!(format.bits_per_sample, 16);
        assert_eq!(pcm.len(), 16_000);
        source.pop();
        assert!(import_kws_model_bytes(dir.path(), "bad.wav", &source).is_err());
    }
}

#[test]
fn kws_capacity_limit_is_explicit_instead_of_silently_ignoring_templates() {
    use soundbot_server::domain::voice::models::import_kws_model_bytes;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("models/kws");
    std::fs::create_dir_all(&root).unwrap();
    let sample = wav(16_000, 1, 1, 500.0);
    for i in 0..64 {
        std::fs::write(root.join(format!("pentelho_{i}.wav")), &sample).unwrap();
    }
    let error = import_kws_model_bytes(dir.path(), "pentelho_extra.wav", &sample).unwrap_err();
    assert!(error.to_string().contains("64 amostras"));
    assert!(!root.join("pentelho_extra.wav").exists());
    // Replacement of a legacy filename remains supported at capacity.
    import_kws_model_bytes(dir.path(), "pentelho_0.wav", &sample).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn kws_preview_and_runtime_do_not_follow_external_symlinks() {
    use soundbot_server::domain::voice::kws_native::NativeAcousticKwsDetector;
    let (state, dir) = test_state();
    let outside = tempfile::tempdir().unwrap();
    let root = dir.path().join("models/kws");
    std::fs::create_dir_all(&root).unwrap();
    let target = outside.path().join("private.wav");
    std::fs::write(&target, wav(16_000, 1, 1, 500.0)).unwrap();
    std::os::unix::fs::symlink(&target, root.join("pentelho.wav")).unwrap();
    assert_eq!(
        NativeAcousticKwsDetector::from_env(dir.path()).template_count(),
        0
    );
    let app = build_router(state);
    let cookie = login_as(&app, "admin", "secret123").await;
    let (status, _, _) = send_json(
        &app,
        Method::GET,
        "/api/voice-triggers/models/native_kws/pentelho.wav",
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
