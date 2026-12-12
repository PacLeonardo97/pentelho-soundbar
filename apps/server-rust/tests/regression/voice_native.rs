use soundbot_server::domain::voice::bootstrap::{extract_zip_to_dir, validate_native_binary};
use std::io::Write;
use zip::write::SimpleFileOptions;

fn archive(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn native_model_extraction_preserves_installed_models_and_rejects_zip_traversal() {
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("models");
    let zip = dir.path().join("model.zip");
    archive(
        &zip,
        &[
            ("model/am/final.mdl", b"model"),
            ("model/conf/model.conf", b"config"),
        ],
    );
    extract_zip_to_dir(&zip, &models).unwrap();
    assert_eq!(
        std::fs::read(models.join("model/am/final.mdl")).unwrap(),
        b"model"
    );
    archive(&zip, &[("model/am/final.mdl", b"replacement")]);
    assert!(extract_zip_to_dir(&zip, &models).is_err());
    assert_eq!(
        std::fs::read(models.join("model/am/final.mdl")).unwrap(),
        b"model"
    );
    archive(&zip, &[("../outside", b"escape")]);
    assert!(extract_zip_to_dir(&zip, &models).is_err());
    assert!(!dir.path().join("outside").exists());
}

#[test]
fn native_archive_extraction_rejects_multiple_roots_and_truncated_archives() {
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("models");
    let zip = dir.path().join("model.zip");
    archive(&zip, &[("one/file", b"one"), ("two/file", b"two")]);
    assert!(extract_zip_to_dir(&zip, &models).is_err());
    assert!(!models.join("one").exists());
    archive(&zip, &[("model/file", b"ok")]);
    let bytes = std::fs::read(&zip).unwrap();
    std::fs::write(&zip, &bytes[..bytes.len() / 2]).unwrap();
    assert!(extract_zip_to_dir(&zip, &models).is_err());
    assert!(!models.join("model").exists());
}

#[test]
fn voice_runtime_rejects_interpreter_scripts_and_accepts_the_native_server() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("piper");
    std::fs::write(&script, b"#!/usr/bin/env python3\nprint('not native')\n").unwrap();
    assert!(validate_native_binary(script.to_str().unwrap()).is_err());
    assert!(validate_native_binary(std::env::current_exe().unwrap().to_str().unwrap()).is_ok());
}

#[test]
fn voice_service_dispatches_stt_purely_through_provider_registry_and_handles_model_unload() {
    use soundbot_server::domain::voice::engine::{
        ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState,
        SttProvider, TranscriptionRequest, TranscriptionResult, VoiceError,
    };
    use soundbot_server::domain::voice::service::VoiceTriggerService;
    use soundbot_server::infrastructure::db::Database;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct CustomTestStt {
        unloaded: Arc<AtomicBool>,
    }
    impl SttProvider for CustomTestStt {
        fn id(&self) -> &'static str {
            "custom_dip_stt"
        }
        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities {
                offline: true,
                streaming: false,
                supports_custom_models: true,
                commercial_opt_in: false,
                languages: vec!["pt-BR".to_owned()],
                sample_rates_hz: vec![16_000],
            }
        }
        fn health(&self) -> ProviderHealth {
            ProviderHealth {
                provider_id: "custom_dip_stt".to_owned(),
                display_name: "Custom DIP STT".to_owned(),
                category: ProviderCategory::Stt,
                state: ProviderLifecycleState::Operational,
                capabilities: self.capabilities(),
                latency_ms: Some(1),
                detail: None,
                last_error: None,
            }
        }
        fn transcribe(
            &self,
            _req: &TranscriptionRequest,
        ) -> Result<TranscriptionResult, VoiceError> {
            Ok(TranscriptionResult {
                provider_id: "custom_dip_stt".to_owned(),
                text: "pausar música".to_owned(),
                confidence: Some(0.99),
                language_detected: Some("pt-BR".to_owned()),
                latency_ms: 1,
            })
        }
        fn unload_model(&self) {
            self.unloaded.store(true, Ordering::SeqCst);
        }
        fn is_model_loaded(&self, model_id: &str) -> bool {
            model_id == "custom-model.bin"
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let db = Database::open_in_memory().unwrap();
    let service = VoiceTriggerService::new(db, dir.path());
    let unloaded = Arc::new(AtomicBool::new(false));
    service
        .provider_registry()
        .register_stt(Arc::new(CustomTestStt {
            unloaded: Arc::clone(&unloaded),
        }));

    let hyp = service
        .transcribe_pcm_standalone(
            &vec![1000i16; 1600],
            "custom_dip_stt",
            "custom-model.bin",
            "pt-BR",
            1,
        )
        .expect("custom registered stt must work without concrete coupling");
    assert_eq!(hyp.text, "pausar música");

    service.on_model_uninstalled(ProviderCategory::Stt, "custom-model.bin");
    assert!(
        unloaded.load(Ordering::SeqCst),
        "uninstalling an active loaded model must unload it from live runtime"
    );
}
