use crate::domain::voice::trigger_engine::normalize_text;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::domain::voice::bootstrap::{resolve_native_bin, validate_native_binary};
use crate::domain::voice::engine::{
    ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState, SttProvider,
    TranscriptionRequest, TranscriptionResult, VoiceError, WorkerSupervisorPolicy,
};
use crate::domain::voice::ports::{
    RecognitionHypothesis, SpeechRecognizer, VOICE_SAMPLE_RATE_HZ, VoiceProvider,
};
use crate::domain::voice::worker_ipc::SupervisedIpcWorker;
use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_VOSK_MODEL_NAME: &str = "vosk-model-small-pt-0.3";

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
    explicit_worker_bin: Option<String>,
    model_path: PathBuf,
    model_name: String,
    worker: Arc<Mutex<SupervisedIpcWorker>>,
    loaded_model: Arc<Mutex<Option<(String, PathBuf)>>>,
    operation: Arc<Mutex<()>>,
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
        let explicit_worker_bin = std::env::var("VOSK_WORKER_BIN")
            .ok()
            .filter(|value| !value.trim().is_empty());
        let model_name =
            std::env::var("VOSK_MODEL_NAME").unwrap_or_else(|_| DEFAULT_VOSK_MODEL_NAME.to_owned());
        let model_path = std::env::var("VOSK_MODEL_PATH").map_or_else(
            |_| data_root.join("models").join(&model_name),
            PathBuf::from,
        );
        Self {
            explicit_worker_bin,
            model_path,
            model_name,
            worker: Self::new_worker(),
            loaded_model: Arc::default(),
            operation: Arc::default(),
        }
    }

    #[must_use]
    pub fn new(worker_bin: String, model_path: PathBuf, model_name: String) -> Self {
        Self {
            explicit_worker_bin: Some(worker_bin),
            model_path,
            model_name,
            worker: Self::new_worker(),
            loaded_model: Arc::default(),
            operation: Arc::default(),
        }
    }

    #[must_use]
    pub fn worker_bin(&self) -> String {
        resolve_native_bin(self.explicit_worker_bin.as_deref(), "soundbot-vosk-worker")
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
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (model_name, model_path) = self
            .loaded_model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| (self.model_name.clone(), self.model_path.clone()));
        if !model_path.is_dir() {
            return Err(AppError::service_unavailable(format!(
                "Modelo Vosk '{}' não encontrado em {}",
                model_name,
                model_path.display()
            )));
        }

        let worker_bin = self.worker_bin();
        validate_native_binary(&worker_bin).map_err(AppError::service_unavailable)?;
        let started = Instant::now();

        let mut bytes = Vec::with_capacity(pcm_16k_mono.len() * 2);
        for &sample in pcm_16k_mono {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        let pcm_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);

        let parsed: VoskJsonOutput = {
            worker.ensure_started(|| {
                let mut cmd = Command::new(&worker_bin);
                cmd.arg(&model_path).arg(VOICE_SAMPLE_RATE_HZ.to_string());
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
        *self
            .loaded_model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((model_name, model_path));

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
    fn preload_model(&self, model_id: &str) -> Result<(), VoiceError> {
        self.recognizer
            .preload_model(model_id)
            .map_err(|err| err.into_voice_error("vosk", "stt", Some(model_id), None))
    }
    fn unload_model(&self) {
        self.recognizer.unload_model();
    }
    fn is_model_loaded(&self, model_id: &str) -> bool {
        self.recognizer.is_model_loaded(model_id)
    }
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
                self.recognizer.lifecycle_state()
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
            .recognize_model(&req.model_id, &req.audio.samples_i16, None)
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

    fn transcribe_restricted(
        &self,
        req: &TranscriptionRequest,
        grammar: &[String],
    ) -> Result<TranscriptionResult, VoiceError> {
        let hyp = self
            .recognizer
            .recognize_model(&req.model_id, &req.audio.samples_i16, Some(grammar))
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
    fn lifecycle_state(&self) -> ProviderLifecycleState {
        if self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_running()
        {
            ProviderLifecycleState::Initialized
        } else {
            ProviderLifecycleState::Configured
        }
    }

    fn recognize_model(
        &self,
        model_id: &str,
        pcm: &[i16],
        grammar: Option<&[String]>,
    ) -> AppResult<RecognitionHypothesis> {
        let _operation = crate::domain::voice::ports::try_voice_operation(&self.operation, "vosk")?;
        if !model_id.is_empty() && !self.is_model_loaded(model_id) {
            self.preload_native_model(model_id)?;
        }
        self.run_vosk(pcm, grammar)
    }
    fn preload_model(&self, model_id: &str) -> AppResult<()> {
        let _operation = crate::domain::voice::ports::try_voice_operation(&self.operation, "vosk")?;
        self.preload_native_model(model_id)
    }
    fn unload_model(&self) {
        let _operation = self
            .operation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        worker.stop();
    }
    fn is_model_loaded(&self, model_id: &str) -> bool {
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        worker.is_running()
            && self
                .loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .is_some_and(|(id, _)| id == model_id)
    }
    fn recognize_restricted(
        &self,
        pcm_16k_mono: &[i16],
        grammar: &[String],
    ) -> AppResult<RecognitionHypothesis> {
        let _operation = self
            .operation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.run_vosk(pcm_16k_mono, Some(grammar))
    }

    fn recognize_free(&self, pcm_16k_mono: &[i16]) -> AppResult<RecognitionHypothesis> {
        let _operation = self
            .operation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.run_vosk(pcm_16k_mono, None)
    }

    fn probe(&self) -> VoiceProvider {
        let worker_bin = self.worker_bin();
        let started = Instant::now();
        let probe_out = validate_native_binary(&worker_bin)
            .map_err(std::io::Error::other)
            .and_then(|binary| {
                Command::new(binary)
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
            });
        let (has_worker, vosk_err) = match probe_out {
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

        let (available, error) = match (has_worker, has_model) {
            (true, true) => (true, None),
            (false, _) => {
                let suffix = vosk_err.map_or_else(String::new, |d| format!(" — {d}"));
                (
                    false,
                    Some(format!(
                        "Worker Vosk nativo '{worker_bin}' indisponível; execute a instalação nativa de voz{suffix}"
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
pub use crate::domain::voice::trigger_engine::build_restricted_grammar;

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

impl VoskRecognizer {
    fn preload_native_model(&self, model_id: &str) -> AppResult<()> {
        if model_id.is_empty()
            || Path::new(model_id).components().count() != 1
            || model_id == "."
            || model_id == ".."
        {
            return Err(AppError::bad_request(
                "Identificador de modelo Vosk inválido",
            ));
        }
        let path = if model_id == self.model_name {
            self.model_path.clone()
        } else {
            self.model_path
                .parent()
                .ok_or_else(|| AppError::bad_request("Diretório de modelos Vosk inválido"))?
                .join(model_id)
        };
        if !path.is_dir() {
            return Err(AppError::service_unavailable("Modelo Vosk não encontrado"));
        }
        let bin = self.worker_bin();
        validate_native_binary(&bin).map_err(AppError::service_unavailable)?;
        // Validate in a candidate process. Failure preserves the resident previous model.
        let mut candidate = SupervisedIpcWorker::new(
            "vosk-ipc-worker",
            WorkerSupervisorPolicy::default(),
            Duration::from_secs(30),
        );
        candidate.ensure_started(|| {
            let mut cmd = Command::new(&bin);
            cmd.arg(&path).arg(VOICE_SAMPLE_RATE_HZ.to_string());
            cmd
        })?;
        let response: VoskJsonOutput = candidate.request(
            &VoskIpcRequest {
                op: "ping",
                grammar: None,
                pcm_b64: None,
            },
            None,
        )?;
        if !response.ok {
            return Err(AppError::service_unavailable(
                "Falha ao inicializar modelo Vosk",
            ));
        }
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *worker = candidate;
        *self
            .loaded_model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((model_id.to_owned(), path));
        Ok(())
    }
}
