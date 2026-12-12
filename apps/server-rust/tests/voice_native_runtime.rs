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
        let result: serde_json::Value = worker
            .request(&json!({"op":"recognize", "pcm_b64":encoded}), None)
            .unwrap();
        assert_eq!(result["ok"], true);
        assert!(result["text"].as_str().unwrap().contains("pentelho"));
        assert!(result["confidence"].as_f64().unwrap() > 0.0);
        assert_eq!(
            worker.worker_pid(),
            pid,
            "model must stay resident in the same process"
        );
    }
    worker.stop();
    assert!(!worker.is_running());
}
