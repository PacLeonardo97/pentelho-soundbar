use axum::{Json, Router, http::StatusCode, routing::post};
use serde_json::json;
use soundbot_server::domain::voice::engine::{SynthesisRequest, TtsProvider, VoiceError};
use soundbot_server::domain::voice::tts_commercial::{
    CommercialTtsAdapter, CommercialTtsConfig, CommercialTtsKind,
};

fn request(kind: CommercialTtsKind) -> SynthesisRequest {
    SynthesisRequest {
        text: "sensitive input never echo".into(),
        provider_id: kind.id().into(),
        model_id: "test-model".into(),
        voice: "test-voice".into(),
        language: "pt-BR".into(),
        speed: 1.0,
        volume: 80,
        speaker_id: None,
    }
}

fn adapter(
    kind: CommercialTtsKind,
    endpoint: String,
    path: &std::path::Path,
) -> CommercialTtsAdapter {
    CommercialTtsAdapter::new(
        kind,
        CommercialTtsConfig {
            enabled: true,
            endpoint_url: endpoint,
            api_key: Some(if kind == CommercialTtsKind::AmazonPolly { json!({"accessKeyId":"test-access", "secretAccessKey":"sensitive-key-value", "sessionToken":"test-session"}).to_string() } else { "sensitive-key-value".into() }),
            region: Some("test".into()),
            voice_id: Some("test-voice".into()),
            timeout_ms: 1000,
        },
    )
    .with_output_dir(path.to_owned())
    .with_local_test_transport()
}

#[tokio::test]
async fn remote_http_errors_preserve_status_and_provider_diagnostics_without_secrets() {
    for kind in [
        CommercialTtsKind::ElevenLabs,
        CommercialTtsKind::AzureSpeech,
        CommercialTtsKind::AmazonPolly,
        CommercialTtsKind::CustomRemote,
    ] {
        for status in [400, 401, 402, 403, 404, 422, 429, 500, 502, 503] {
            let body = match kind {
                CommercialTtsKind::ElevenLabs => {
                    json!({"detail":{"status":"voice_not_found","message":"invalid voice sensitive-key-value sensitive input never echo"},"api_key":"sensitive-key-value"})
                }
                CommercialTtsKind::AzureSpeech => {
                    json!({"error":{"code":"InvalidVoice","message":"invalid voice sensitive-key-value sensitive input never echo"},"request":{"text":"sensitive input never echo"}})
                }
                CommercialTtsKind::AmazonPolly => {
                    json!({"__type":"InvalidVoiceException","message":"invalid voice sensitive-key-value sensitive input never echo"})
                }
                CommercialTtsKind::CustomRemote => {
                    json!({"code":"invalid_voice","message":"invalid voice sensitive-key-value sensitive input never echo", "authorization":"Bearer private-token"})
                }
            };
            let router = Router::new().fallback(post(move || {
                let body = body.clone();
                async move { (StatusCode::from_u16(status).unwrap(), Json(body)) }
            }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            let dir = tempfile::tempdir().unwrap();
            let adapter = adapter(kind, endpoint, dir.path());
            let error = tokio::task::spawn_blocking(move || adapter.synthesize(&request(kind)))
                .await
                .unwrap()
                .unwrap_err();
            assert_eq!(error.http_status, Some(status));
            assert!(error.provider_code.is_some());
            assert!(error.technical_details.contains("invalid voice"));
            assert_eq!(error.category, "tts");
            assert_eq!(error.model.as_deref(), Some("test-model"));
            assert_eq!(error.voice.as_deref(), Some("test-voice"));
            let diagnostic = serde_json::to_string(&error).unwrap();
            assert!(!diagnostic.contains("sensitive-key-value"), "{diagnostic}");
            assert!(!diagnostic.contains("sensitive input never echo"));
            assert!(!diagnostic.contains("private-token"));
            assert!(uuid::Uuid::parse_str(&error.correlation_id).is_ok());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            server.abort();
        }
    }
}

#[tokio::test]
async fn remote_timeout_connection_and_invalid_response_are_distinct() {
    let router = Router::new().fallback(post(|| async {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        "late"
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let provider = adapter(
        CommercialTtsKind::CustomRemote,
        format!("http://{addr}"),
        dir.path(),
    );
    let error = tokio::task::spawn_blocking(move || {
        provider.synthesize(&request(CommercialTtsKind::CustomRemote))
    })
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(error.code, "timeout");
    assert_eq!(error.http_status, None);
    server.abort();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = closed.local_addr().unwrap();
    drop(closed);
    let provider = adapter(
        CommercialTtsKind::CustomRemote,
        format!("http://{addr}"),
        dir.path(),
    );
    let error = tokio::task::spawn_blocking(move || {
        provider.synthesize(&request(CommercialTtsKind::CustomRemote))
    })
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(error.code, "connection_failed");
    let invalid = VoiceError::remote(
        "custom",
        Some(200),
        Some(0),
        "<html>bad gateway</html>",
        &[],
    );
    assert_eq!(invalid.code, "invalid_response");
}

#[test]
fn local_failure_categories_and_serialization_are_stable() {
    for (details, code) in [
        ("Modelo Piper não encontrado", "model_not_found"),
        ("corrupt checksum", "model_invalid"),
        ("Binário Piper indisponível", "dependency_missing"),
        ("SIGILL illegal instruction", "architecture_incompatible"),
        ("out of memory", "out_of_memory"),
        ("falha ao inicializar", "initialization_failed"),
        ("timeout", "timeout"),
        ("worker SIGSEGV", "worker_failed"),
        ("falha na inferência", "inference_failed"),
    ] {
        let error =
            VoiceError::recoverable("local", details).context("stt", Some("test-model"), None);
        assert_eq!(error.code, code, "{details}");
        assert_ne!(error.message, "");
        assert_ne!(error.recommended_action, "");
        assert_eq!(
            serde_json::from_str::<VoiceError>(&serde_json::to_string(&error).unwrap()).unwrap(),
            error
        );
    }
    let error = VoiceError::recoverable(
        "custom",
        "Authorization: Bearer private\napi_key=private\nhttps://user:pass@example.test?token=private",
    );
    assert!(!serde_json::to_string(&error).unwrap().contains("private"));
}

#[tokio::test]
async fn rest_voice_error_keeps_structured_diagnostic_and_correlation() {
    use axum::response::IntoResponse;
    use http_body_util::BodyExt;
    use soundbot_server::shared::error::AppError;
    let error = VoiceError::remote(
        "elevenlabs",
        Some(404),
        Some(22),
        r#"{"detail":{"status":"voice_not_found","message":"Voice unavailable"}}"#,
        &[],
    );
    let correlation = error.correlation_id.clone();
    let response = AppError::from(error).into_response();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["diagnostic"]["httpStatus"], 404);
    assert_eq!(body["diagnostic"]["providerCode"], "voice_not_found");
    assert_eq!(body["diagnostic"]["correlationId"], correlation);
}

#[test]
fn real_local_model_validation_reports_missing_and_corrupted_files() {
    use soundbot_server::domain::voice::engine::{
        AudioFrame, AudioSource, SttProvider, TranscriptionRequest,
    };
    use soundbot_server::domain::voice::whisper::{WhisperRecognizer, WhisperSttProvider};
    let dir = tempfile::tempdir().unwrap();
    let recognizer = std::sync::Arc::new(WhisperRecognizer::new(dir.path().to_owned()));
    let provider = WhisperSttProvider::new(recognizer, "ggml-missing.bin");
    let mut request = TranscriptionRequest {
        model_id: "ggml-missing.bin".into(),
        language: "pt".into(),
        threads: 1,
        timeout_ms: 1000,
        initial_prompt: None,
        audio: AudioFrame::canonical_16k(
            AudioSource::TestFixture {
                label: "diagnostic".into(),
            },
            std::time::Instant::now(),
            vec![10_000; 1600],
        ),
    };
    let missing = provider.transcribe(&request).unwrap_err();
    assert_eq!(missing.code, "model_not_found");
    assert_eq!(missing.model.as_deref(), Some("ggml-missing.bin"));
    request.model_id = "ggml-corrupted.bin".into();
    std::fs::write(dir.path().join(&request.model_id), vec![0; 4096]).unwrap();
    let corrupted = provider.transcribe(&request).unwrap_err();
    assert_eq!(corrupted.code, "model_invalid");
    assert_eq!(corrupted.category, "stt");
}

#[cfg(unix)]
#[test]
fn real_worker_crash_and_timeout_produce_different_diagnostics() {
    use soundbot_server::domain::voice::engine::WorkerSupervisorPolicy;
    use soundbot_server::domain::voice::worker_ipc::SupervisedIpcWorker;
    use std::time::Duration;
    for (script, expected) in [
        ("read line; exit 1", "worker_failed"),
        ("read line; exit 132", "architecture_incompatible"),
        ("read line; sleep 1", "timeout"),
    ] {
        let mut worker = SupervisedIpcWorker::new(
            "test",
            WorkerSupervisorPolicy::default(),
            Duration::from_millis(250),
        );
        worker
            .ensure_started_program(std::path::Path::new("/bin/sh"), &["-c", script])
            .unwrap();
        let error = worker
            .request::<_, serde_json::Value>(
                &json!({"ping":true}),
                Some(Duration::from_millis(100)),
            )
            .unwrap_err()
            .into_voice_error("whisper", "stt", Some("test-model"), None);
        assert_eq!(error.code, expected);
        assert!(!worker.is_running());
    }
}

#[tokio::test]
async fn invalid_audio_and_non_json_http_error_keep_sanitized_response_body() {
    for (status, body, code) in [
        (200, "{}", "invalid_response"),
        (503, "upstream unavailable", "provider_unavailable"),
    ] {
        let router = Router::new().fallback(post(move || async move {
            (StatusCode::from_u16(status).unwrap(), body)
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let provider = adapter(
            CommercialTtsKind::CustomRemote,
            format!("http://{addr}"),
            dir.path(),
        );
        let error = tokio::task::spawn_blocking(move || {
            provider.synthesize(&request(CommercialTtsKind::CustomRemote))
        })
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.http_status, Some(status));
        assert_eq!(error.response_body.as_deref(), Some(body));
        server.abort();
    }
}

#[test]
fn provider_response_body_is_preserved_beyond_the_technical_log_excerpt() {
    let message = "diagnostic information ".repeat(1500);
    let body =
        json!({"error":{"code":"invalid_voice","message": message}, "apiKey":"private-value"})
            .to_string();
    let error = VoiceError::remote("custom", Some(422), Some(22), &body, &["private-value"]);
    let preserved: serde_json::Value =
        serde_json::from_str(error.response_body.as_ref().unwrap()).unwrap();
    assert_eq!(preserved["error"]["message"], message);
    assert_eq!(preserved["apiKey"], "[REDACTED]");
    assert!(error.technical_details.len() < message.len());
}

#[tokio::test]
async fn commercial_adapters_authenticate_and_send_supported_provider_contracts() {
    use axum::{body::Bytes, http::HeaderMap};
    for kind in [
        CommercialTtsKind::ElevenLabs,
        CommercialTtsKind::AzureSpeech,
        CommercialTtsKind::AmazonPolly,
        CommercialTtsKind::CustomRemote,
    ] {
        let router =
            Router::new().fallback(post(move |headers: HeaderMap, body: Bytes| async move {
                match kind {
                    CommercialTtsKind::ElevenLabs => {
                        assert_eq!(headers["xi-api-key"], "sensitive-key-value");
                        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(value["model_id"], "neural");
                        assert_eq!(value["voice_settings"]["speed"], 1.0);
                    }
                    CommercialTtsKind::AzureSpeech => {
                        assert_eq!(headers["ocp-apim-subscription-key"], "sensitive-key-value");
                        assert_eq!(
                            headers["x-microsoft-outputformat"],
                            "riff-24khz-16bit-mono-pcm"
                        );
                        let ssml = std::str::from_utf8(&body).unwrap();
                        assert!(ssml.contains("xmlns='http://www.w3.org/2001/10/synthesis'"));
                        assert!(ssml.contains("<prosody rate='+0%'>"));
                    }
                    CommercialTtsKind::AmazonPolly => {
                        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(value["Engine"], "neural");
                        assert_eq!(value["VoiceId"], "test-voice");
                        assert_eq!(value["OutputFormat"], "pcm");
                        assert_eq!(headers["x-amz-security-token"], "test-session");
                        verify_aws_signature(&headers, &body);
                    }
                    CommercialTtsKind::CustomRemote => {
                        assert_eq!(headers["authorization"], "Bearer sensitive-key-value");
                        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                        assert_eq!(value["voice"], "test-voice");
                    }
                }
                soundbot_server::domain::voice::tts_commercial::normalize_remote_audio_to_wav(
                    CommercialTtsKind::ElevenLabs,
                    &vec![0u8; 3200],
                )
                .unwrap()
                .0
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/v1/speech", listener.local_addr().unwrap());
        let server = tokio::spawn(async {
            axum::serve(listener, router).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let provider = adapter(kind, endpoint, dir.path());
        let mut req = request(kind);
        req.model_id = "neural".into();
        let output = tokio::task::spawn_blocking(move || provider.synthesize(&req))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&std::fs::read(output.wav_path).unwrap()[..4], b"RIFF");
        server.abort();
    }
}

fn verify_aws_signature(headers: &axum::http::HeaderMap, body: &[u8]) {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    // Independent verification of the signature generated by curl, without AWS requests.
    fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
        let mut block = [0u8; 64];
        let key = if key.len() > 64 {
            Sha256::digest(key).to_vec()
        } else {
            key.to_vec()
        };
        block[..key.len()].copy_from_slice(&key);
        let inner: Vec<_> = block
            .iter()
            .map(|b| b ^ 0x36)
            .chain(message.iter().copied())
            .collect();
        let outer: Vec<_> = block
            .iter()
            .map(|b| b ^ 0x5c)
            .chain(Sha256::digest(&inner))
            .collect();
        Sha256::digest(&outer).to_vec()
    }
    let auth = headers["authorization"].to_str().unwrap();
    assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=test-access/"));
    let credential = auth
        .split("Credential=")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    let scope = credential.split_once('/').unwrap().1;
    let parts: Vec<_> = scope.split('/').collect();
    assert_eq!(&parts[1..], &["test", "polly", "aws4_request"]);
    let signed = auth
        .split("SignedHeaders=")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    let mut canonical_headers = String::new();
    for name in signed.split(';') {
        writeln!(
            canonical_headers,
            "{name}:{}",
            headers[name]
                .to_str()
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        )
        .unwrap();
    }
    let canonical = format!(
        "POST\n/v1/speech\n\n{canonical_headers}\n{signed}\n{}",
        hex::encode(Sha256::digest(body))
    );
    let timestamp = headers["x-amz-date"].to_str().unwrap();
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let date_key = hmac(b"AWS4sensitive-key-value", parts[0].as_bytes());
    let region_key = hmac(&date_key, parts[1].as_bytes());
    let service_key = hmac(&region_key, b"polly");
    let signing_key = hmac(&service_key, b"aws4_request");
    let expected = hex::encode(hmac(&signing_key, to_sign.as_bytes()));
    assert_eq!(auth.split("Signature=").nth(1).unwrap(), expected);
}

#[test]
fn escaped_input_and_stored_aws_credentials_never_leak_in_diagnostics_or_debug() {
    let error = VoiceError::remote(
        "azure_speech",
        Some(400),
        Some(22),
        "<error>invalid &lt;private&gt;&apos;message</error>",
        &["<private>'message"],
    );
    let serialized = serde_json::to_string(&error).unwrap();
    assert!(!serialized.contains("private"));
    let config = soundbot_server::domain::voice::configuration::StoredProviderConfigData {
        api_key: Some("aws-secret-value".into()),
        ..Default::default()
    };
    assert!(!format!("{config:?}").contains("aws-secret-value"));
}
