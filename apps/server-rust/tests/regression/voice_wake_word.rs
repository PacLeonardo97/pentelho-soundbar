//! Regression: phonetic Whisper wake variants still match pattern triggers.
#[path = "../voice_triggers/http_support.rs"]
mod http_support;
use axum::http::{Method, StatusCode};
use http_support::{login_as, send_json, test_state};
use serde_json::json;
use soundbot_server::app::build_router;

#[tokio::test]
async fn regression_whisper_phonetic_wake_variants_still_match_pattern_triggers() {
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

    // Real Whisper transcriptions observed in SQLite history where wake word was slightly altered.
    for (spoken, expected_query) in [
        (
            "Pentelho, Ele tocar música, malonas assassinas.",
            "malonas assassinas",
        ),
        (
            "Pentelho, Peintelho, tocar música, mamonas assassinas.",
            "mamonas assassinas",
        ),
        (
            "Pentelho, tocar musica mamonas assassinas",
            "mamonas assassinas",
        ),
    ] {
        let (status, _, sim) = send_json(
            &app,
            Method::POST,
            "/api/voice-triggers/simulate",
            Some(&cookie),
            Some(json!({ "text": spoken, "dryRun": true })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sim["recognized"], json!(true), "failed on: {spoken}");
        assert_eq!(sim["parameters"]["query"], json!(expected_query));
    }
}
