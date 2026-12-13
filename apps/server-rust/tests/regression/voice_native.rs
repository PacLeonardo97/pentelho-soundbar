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

#[test]
fn ipc_deadline_covers_saturated_stdin_and_cancellation_bypasses_request_lock() {
    use soundbot_server::domain::voice::{
        engine::WorkerSupervisorPolicy, worker_ipc::SupervisedIpcWorker,
    };
    use std::{
        process::Command,
        sync::{Arc, Mutex, mpsc},
        time::{Duration, Instant},
    };
    let mut worker = SupervisedIpcWorker::new(
        "blocked",
        WorkerSupervisorPolicy::default(),
        Duration::from_secs(2),
    );
    worker
        .ensure_started(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "exec sleep 5"]);
            cmd
        })
        .unwrap();
    let started = Instant::now();
    let error = worker
        .request::<_, serde_json::Value>(
            &"x".repeat(2 * 1024 * 1024),
            Some(Duration::from_millis(100)),
        )
        .unwrap_err();
    assert_eq!(
        error.into_voice_error("blocked", "worker", None, None).code,
        "timeout"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!worker.is_running());

    let mut worker = SupervisedIpcWorker::new(
        "cancel",
        WorkerSupervisorPolicy::default(),
        Duration::from_secs(20),
    );
    worker
        .ensure_started(|| {
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", "exec sleep 20"]);
            cmd
        })
        .unwrap();
    let cancel = worker.cancellation_handle();
    let shared = Arc::new(Mutex::new(worker));
    let (entered, ready) = mpsc::channel();
    let request_worker = shared.clone();
    let request = std::thread::spawn(move || {
        let mut worker = request_worker.lock().unwrap();
        entered.send(()).unwrap();
        worker.request::<_, serde_json::Value>(&serde_json::json!({"op":"ping"}), None)
    });
    ready.recv_timeout(Duration::from_secs(1)).unwrap();
    let started = Instant::now();
    cancel.cancel();
    assert_eq!(
        request
            .join()
            .unwrap()
            .unwrap_err()
            .into_voice_error("cancel", "worker", None, None)
            .code,
        "cancelled"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!shared.lock().unwrap().is_running());
    assert_eq!(shared.lock().unwrap().health().consecutive_crashes, 0);
}

#[test]
fn ipc_rejects_oversized_frames_and_invalid_json_and_reaps_worker() {
    use soundbot_server::domain::voice::{
        engine::WorkerSupervisorPolicy, worker_ipc::SupervisedIpcWorker,
    };
    use std::{process::Command, time::Duration};
    for script in [
        "printf '%0300000d\\n' 0; exec sleep 5",
        "printf 'not-json\\n'; exec sleep 5",
    ] {
        let mut worker = SupervisedIpcWorker::new(
            "invalid",
            WorkerSupervisorPolicy::default(),
            Duration::from_secs(2),
        );
        worker
            .ensure_started(|| {
                let mut cmd = Command::new("/bin/sh");
                cmd.args(["-c", script]);
                cmd
            })
            .unwrap();
        let error = worker
            .request::<_, serde_json::Value>(&serde_json::json!({"op":"ping"}), None)
            .unwrap_err();
        assert!(
            error
                .into_voice_error("invalid", "worker", None, None)
                .technical_details
                .contains("IPC")
        );
        assert!(!worker.is_running());
        assert_eq!(worker.health().consecutive_crashes, 1);
    }
}

#[test]
fn orchestration_depends_on_ports_and_composition_root_owns_native_providers() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let service = std::fs::read_to_string(root.join("src/domain/voice/service.rs")).unwrap();
    for concrete in [
        "WhisperRecognizer",
        "NativeAcousticKwsDetector",
        "LocalTtsService",
        "CommercialTtsAdapter",
        "EarshotVadSegmenter",
        "VoskRecognizer",
        "VoiceTriggersRepository",
        "infrastructure::",
    ] {
        assert!(
            !service.contains(concrete),
            "orchestrator depends on {concrete}"
        );
    }
    let root =
        std::fs::read_to_string(root.join("src/infrastructure/voice_composition.rs")).unwrap();
    assert!(root.contains("register_stt"));
    assert!(root.contains("register_kws"));
    assert!(root.contains("register_vad"));
    assert!(root.contains("register_tts"));
}
