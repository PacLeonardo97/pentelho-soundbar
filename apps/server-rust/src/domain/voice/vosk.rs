use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::domain::voice::bootstrap::{resolve_venv_dir, resolve_vosk_python_bin};
use crate::domain::voice::engine::{
    ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState, SttProvider,
    TranscriptionRequest, TranscriptionResult, VoiceError, WorkerSupervisorPolicy,
};
use crate::domain::voice::ports::{
    RecognitionHypothesis, SpeechRecognizer, VOICE_SAMPLE_RATE_HZ, VoiceProvider,
};
use crate::domain::voice::trigger_engine::normalize_text;
use crate::domain::voice::worker_ipc::SupervisedIpcWorker;
use crate::infrastructure::repositories::voice_triggers::VoiceTrigger;
use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_VOSK_MODEL_NAME: &str = "vosk-model-small-pt-0.3";

/// Persistent NDJSON IPC worker for offline Vosk (`vosk-model-small-pt-0.3`).
/// Loads `Model(model_path)` ONCE into resident memory and serves requests over stdin/stdout,
/// eliminating per-utterance Python process startup and model reload overhead.
const VOSK_PERSISTENT_WORKER_SCRIPT: &str = r#"
import base64, json, sys
from vosk import Model, KaldiRecognizer, SetLogLevel

SetLogLevel(-1)
model_path = sys.argv[1]
sample_rate = int(sys.argv[2])
model = Model(model_path)

for raw_line in sys.stdin:
    line = raw_line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        op = req.get("op")
        if op == "ping":
            print(json.dumps({"ok": True, "text": "", "confidence": None}), flush=True)
            continue
        if op == "shutdown":
            print(json.dumps({"ok": True, "text": "", "confidence": None}), flush=True)
            break
        grammar = req.get("grammar")
        grammar_json = json.dumps(grammar) if grammar else None
        rec = KaldiRecognizer(model, sample_rate, grammar_json) if grammar_json else KaldiRecognizer(model, sample_rate)
        rec.SetWords(True)
        pcm = base64.b64decode(req.get("pcm_b64") or "")
        chunk = 4000
        for i in range(0, len(pcm), chunk):
            rec.AcceptWaveform(pcm[i:i+chunk])
        res = json.loads(rec.FinalResult())
        text = (res.get("text") or "").strip()
        words = res.get("result") or []
        if words:
            real_words = [w for w in words if (w.get("word") or "") != "[unk]" and "conf" in w]
            target_words = real_words if real_words else [w for w in words if "conf" in w]
            confs = [float(w["conf"]) for w in target_words]
            conf = (sum(confs) / len(confs)) if confs else None
        else:
            conf = None
        print(json.dumps({"ok": True, "text": text, "confidence": conf}), flush=True)
    except Exception as exc:
        print(json.dumps({"ok": False, "error": str(exc), "text": "", "confidence": None}), flush=True)
"#;

#[derive(Debug, Serialize)]
struct VoskIpcRequest<'a> {
    op: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    grammar: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pcm_b64: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VoskJsonOutput {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    confidence: Option<f64>,
}

/// Offline Vosk recognizer configured for `vosk-model-small-pt-0.3`.
/// Keeps the Vosk model resident inside a supervised persistent IPC worker across utterances.
#[derive(Clone)]
pub struct VoskRecognizer {
    explicit_python_bin: Option<String>,
    venv_dir: PathBuf,
    model_path: PathBuf,
    model_name: String,
    worker: Arc<Mutex<SupervisedIpcWorker>>,
}

impl std::fmt::Debug for VoskRecognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoskRecognizer")
            .field("model_name", &self.model_name)
            .field("model_path", &self.model_path)
            .finish_non_exhaustive()
    }
}

impl VoskRecognizer {
    fn new_worker() -> Arc<Mutex<SupervisedIpcWorker>> {
        Arc::new(Mutex::new(SupervisedIpcWorker::new(
            "vosk-ipc-worker",
            WorkerSupervisorPolicy::default(),
            Duration::from_secs(10),
        )))
    }

    #[must_use]
    pub fn from_env(data_root: &Path) -> Self {
        let explicit_python_bin = std::env::var("VOSK_PYTHON_BIN")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let base_dir = std::env::current_dir().unwrap_or_else(|_| data_root.to_path_buf());
        let venv_dir = resolve_venv_dir(&base_dir);
        let model_name =
            std::env::var("VOSK_MODEL_NAME").unwrap_or_else(|_| DEFAULT_VOSK_MODEL_NAME.to_owned());
        let model_path = std::env::var("VOSK_MODEL_PATH").map_or_else(
            |_| data_root.join("models").join(&model_name),
            PathBuf::from,
        );
        Self {
            explicit_python_bin,
            venv_dir,
            model_path,
            model_name,
            worker: Self::new_worker(),
        }
    }

    #[must_use]
    pub fn new(python_bin: String, model_path: PathBuf, model_name: String) -> Self {
        Self {
            explicit_python_bin: Some(python_bin),
            venv_dir: PathBuf::new(),
            model_path,
            model_name,
            worker: Self::new_worker(),
        }
    }

    #[must_use]
    pub fn python_bin(&self) -> String {
        resolve_vosk_python_bin(self.explicit_python_bin.as_deref(), &self.venv_dir)
    }

    #[must_use]
    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    fn run_vosk(
        &self,
        pcm_16k_mono: &[i16],
        grammar: Option<&[String]>,
    ) -> AppResult<RecognitionHypothesis> {
        if !self.model_path.is_dir() {
            return Err(AppError::service_unavailable(format!(
                "Modelo Vosk '{}' não encontrado em {}",
                self.model_name,
                self.model_path.display()
            )));
        }

        let python_bin = self.python_bin();
        let model_path = self.model_path.clone();
        let started = Instant::now();

        let mut bytes = Vec::with_capacity(pcm_16k_mono.len() * 2);
        for &sample in pcm_16k_mono {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let pcm_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);

        let parsed: VoskJsonOutput = {
            let mut worker = self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            worker.ensure_started(|| {
                let mut cmd = Command::new(&python_bin);
                cmd.arg("-u")
                    .arg("-c")
                    .arg(VOSK_PERSISTENT_WORKER_SCRIPT)
                    .arg(&model_path)
                    .arg(VOICE_SAMPLE_RATE_HZ.to_string());
                cmd
            })?;
            worker.request(
                &VoskIpcRequest {
                    op: "recognize",
                    grammar,
                    pcm_b64: Some(pcm_b64),
                },
                Some(Duration::from_secs(10)),
            )?
        };

        if !parsed.ok {
            return Err(AppError::service_unavailable(format!(
                "Erro no reconhecedor Vosk: {}",
                parsed
                    .error
                    .unwrap_or_else(|| "erro desconhecido".to_owned())
            )));
        }

        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);

        // Unknown confidence (`None`) MUST NEVER be inflated to 1.0 — treat as 0.0 so
        // callers reject detections that lack real acoustic word confidence scores.
        let confidence = parsed.confidence.map_or(0.0, |c| c.clamp(0.0, 1.0));

        Ok(RecognitionHypothesis {
            text: parsed.text,
            confidence,
            latency_ms,
        })
    }
}

/// Pure-domain [`SttProvider`] adapter backed by [`SpeechRecognizer`] (Vosk offline STT).
pub struct VoskSttProvider {
    recognizer: Arc<dyn SpeechRecognizer>,
}

impl VoskSttProvider {
    #[must_use]
    pub fn new(recognizer: Arc<dyn SpeechRecognizer>) -> Self {
        Self { recognizer }
    }
}

impl SttProvider for VoskSttProvider {
    fn id(&self) -> &'static str {
        "vosk"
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
        let probe = self.recognizer.probe();
        ProviderHealth {
            provider_id: "vosk".to_owned(),
            display_name: "Vosk Offline STT".to_owned(),
            category: ProviderCategory::Stt,
            state: if probe.available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            capabilities: self.capabilities(),
            latency_ms: probe.latency_ms,
            detail: Some("Persistent supervised IPC worker (pt-BR)".to_owned()),
            last_error: probe.error,
        }
    }

    fn transcribe(&self, req: &TranscriptionRequest) -> Result<TranscriptionResult, VoiceError> {
        let hyp = self
            .recognizer
            .recognize_free(&req.audio.samples_i16)
            .map_err(|err| {
                VoiceError::recoverable("vosk", err.to_string()).context(
                    "stt",
                    Some(&req.model_id),
                    None,
                )
            })?;
        let confidence = (hyp.confidence > 0.0 && hyp.confidence.is_finite())
            .then_some(hyp.confidence.clamp(0.0, 1.0));
        Ok(TranscriptionResult {
            provider_id: "vosk".to_owned(),
            text: hyp.text,
            confidence,
            language_detected: Some("pt-BR".to_owned()),
            latency_ms: hyp.latency_ms,
        })
    }
}

impl SpeechRecognizer for VoskRecognizer {
    fn recognize_restricted(
        &self,
        pcm_16k_mono: &[i16],
        grammar: &[String],
    ) -> AppResult<RecognitionHypothesis> {
        self.run_vosk(pcm_16k_mono, Some(grammar))
    }

    fn recognize_free(&self, pcm_16k_mono: &[i16]) -> AppResult<RecognitionHypothesis> {
        self.run_vosk(pcm_16k_mono, None)
    }

    fn probe(&self) -> VoiceProvider {
        let python_bin = self.python_bin();
        let started = Instant::now();
        let probe_out = Command::new(&python_bin)
            .args(["-c", "import vosk"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();
        let (has_vosk, vosk_err) = match probe_out {
            Ok(out) if out.status.success() => (true, None),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                let detail = stderr
                    .lines()
                    .last()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned);
                (false, detail)
            }
            Err(err) => (false, Some(err.to_string())),
        };
        let has_model = self.model_path.is_dir();
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);

        let (available, error) = match (has_vosk, has_model) {
            (true, true) => (true, None),
            (false, _) => {
                let suffix = vosk_err.map_or_else(String::new, |d| format!(" — {d}"));
                (
                    false,
                    Some(format!(
                        "Falha ao carregar 'vosk' em '{python_bin}' (ARM64/RPi5: pip install vosk + libatomic1){suffix}"
                    )),
                )
            }
            (true, false) => (
                false,
                Some(format!(
                    "Modelo '{}' não encontrado em {}",
                    self.model_name,
                    self.model_path.display()
                )),
            ),
        };

        VoiceProvider {
            id: "vosk".to_owned(),
            name: format!("Vosk Offline ({})", self.model_name),
            kind: "stt".to_owned(),
            available,
            latency_ms: if available { Some(latency_ms) } else { None },
            error,
        }
    }
}

/// Builds a compact Vosk restricted grammar (`Vec<String>`) from the wake word and
/// all enabled triggers. Always includes `"[unk]"` so out-of-vocabulary speech is rejected.
#[must_use]
pub fn build_restricted_grammar(wake_word: &str, triggers: &[VoiceTrigger]) -> Vec<String> {
    let mut phrases = BTreeSet::new();
    let norm_wake = normalize_text(wake_word);
    if !norm_wake.is_empty() {
        phrases.insert(norm_wake.clone());
    }

    for trigger in triggers.iter().filter(|t| t.enabled) {
        for raw_phrase in &trigger.phrases {
            // Strip `{placeholder}` tokens so Vosk grammar contains only spoken static words.
            let static_part = strip_placeholders(raw_phrase);
            let norm = normalize_text(&static_part);
            if !norm.is_empty() {
                phrases.insert(norm.clone());
                if trigger.require_wake_word && !norm_wake.is_empty() {
                    phrases.insert(format!("{norm_wake} {norm}"));
                }
            }
        }
    }

    let mut grammar: Vec<String> = phrases.into_iter().collect();
    grammar.push("[unk]".to_owned());
    grammar
}

/// Builds the minimal restricted grammar for Wake Word detection (`[wake_word, "[unk]"]`).
#[must_use]
pub fn build_wake_word_grammar(wake_word: &str) -> Vec<String> {
    let norm = normalize_text(wake_word);
    let mut grammar = Vec::with_capacity(2);
    if !norm.is_empty() {
        grammar.push(norm);
    }
    grammar.push("[unk]".to_owned());
    grammar
}

fn strip_placeholders(phrase: &str) -> String {
    let mut out = String::with_capacity(phrase.len());
    let mut in_brace = false;
    for ch in phrase.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            _ if !in_brace => out.push(ch),
            _ => {}
        }
    }
    out
}
