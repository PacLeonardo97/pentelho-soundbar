use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::domain::voice::engine::{
    ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState, SttProvider,
    TranscriptionRequest, TranscriptionResult, VoiceError, WorkerHealthSnapshot,
    WorkerSupervisorPolicy,
};
use crate::domain::voice::ports::{RecognitionHypothesis, VoiceProvider};
use crate::domain::voice::worker_ipc::SupervisedIpcWorker;
use crate::infrastructure::observability::flush_stdio;
use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_WHISPER_MODEL: &str = "ggml-base-q5_1.bin";
pub const DEFAULT_WHISPER_THREADS: u8 = 2;
pub const DEFAULT_WHISPER_TIMEOUT_MS: u64 = 12_000;

/// Explicit lifecycle state of the offline Whisper engine so health/status never conflates
/// "file exists on disk" with "native engine initialized and operational".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhisperEngineState {
    Unavailable,
    Installed,
    Validated,
    Loaded,
    Operational,
    Failed(String),
}

impl WhisperEngineState {
    #[must_use]
    pub fn as_label(&self) -> &'static str {
        match self {
            Self::Unavailable => "indisponível",
            Self::Installed => "instalado",
            Self::Validated => "validado",
            Self::Loaded => "carregado",
            Self::Operational => "operacional",
            Self::Failed(_) => "falha",
        }
    }
}

/// Options controlling a single offline Whisper command transcription.
#[derive(Debug, Clone)]
pub struct WhisperTranscribeOptions {
    pub model_id: String,
    /// `"auto"` for automatic language detection, or ISO-639-1 / BCP-47 (`"pt"`, `"pt-BR"`, `"en"`, `"es"`, ...).
    pub language: String,
    pub threads: u8,
    pub timeout_ms: u64,
    /// Optional short prompt hinting music/command domain without hallucinating phrases.
    pub initial_prompt: Option<String>,
}

impl Default for WhisperTranscribeOptions {
    fn default() -> Self {
        Self {
            model_id: DEFAULT_WHISPER_MODEL.to_owned(),
            language: "auto".to_owned(),
            threads: DEFAULT_WHISPER_THREADS,
            timeout_ms: DEFAULT_WHISPER_TIMEOUT_MS,
            initial_prompt: None,
        }
    }
}

struct LoadedWhisper {
    model_id: String,
    model_path: PathBuf,
    ctx: WhisperContext,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum WhisperWorkerRequest {
    Ping,
    Load {
        model_id: String,
        model_path: String,
    },
    Transcribe {
        model_id: String,
        model_path: String,
        language: String,
        threads: u8,
        timeout_ms: u64,
        initial_prompt: Option<String>,
        pcm_b64: String,
    },
    Unload,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WhisperWorkerResponse {
    ok: bool,
    loaded_model_id: Option<String>,
    text: Option<String>,
    confidence: Option<f64>,
    latency_ms: Option<i64>,
    error: Option<String>,
}

fn detect_whisper_worker_binary() -> Option<PathBuf> {
    if let Ok(flag) = std::env::var("WHISPER_ISOLATION")
        && matches!(
            flag.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "in_process"
        )
    {
        return None;
    }
    if let Ok(bin) = std::env::var("WHISPER_WORKER_BIN")
        && !bin.trim().is_empty()
    {
        return Some(PathBuf::from(bin));
    }
    if let Ok(exe) = std::env::current_exe()
        && exe
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.eq_ignore_ascii_case("soundbot-server"))
    {
        return Some(exe);
    }
    None
}

/// Persistent, offline CPU Whisper recognizer backed by `whisper-rs` (`whisper.cpp`).
///
/// - When running under `soundbot-server` (or `WHISPER_WORKER_BIN`), executes all native FFI
///   calls inside an isolated, persistent `SupervisedIpcWorker` subprocess (`--whisper-worker`)
///   so native crashes (`SIGILL`/`SIGSEGV`/`SIGABRT`/OOM) never take down the backend.
/// - Keeps the active GGML model loaded in memory across transcriptions (never reloads per utterance).
/// - Serializes inference through a dedicated mutex so CPU usage on Raspberry Pi 5 remains bounded.
/// - Always runs in transcription mode (`translate = false`) to preserve mixed Portuguese + English
///   music/artist names.
#[derive(Clone)]
pub struct WhisperRecognizer {
    models_dir: PathBuf,
    loaded: Arc<Mutex<Option<LoadedWhisper>>>,
    worker_bin: Option<PathBuf>,
    worker: Arc<Mutex<SupervisedIpcWorker>>,
    worker_loaded_model: Arc<Mutex<Option<String>>>,
    inference_lock: Arc<Mutex<()>>,
    engine_state: Arc<Mutex<WhisperEngineState>>,
}

impl WhisperRecognizer {
    #[must_use]
    pub fn from_env(data_root: &Path) -> Self {
        let models_dir = std::env::var("WHISPER_MODELS_DIR")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map_or_else(|| data_root.join("models").join("whisper"), PathBuf::from);
        Self::new(models_dir)
    }

    #[must_use]
    pub fn new(models_dir: PathBuf) -> Self {
        Self::with_optional_worker(models_dir, detect_whisper_worker_binary())
    }

    #[must_use]
    pub fn with_worker_binary(models_dir: PathBuf, worker_bin: PathBuf) -> Self {
        Self::with_optional_worker(models_dir, Some(worker_bin))
    }

    fn with_optional_worker(models_dir: PathBuf, worker_bin: Option<PathBuf>) -> Self {
        let worker = SupervisedIpcWorker::new(
            "whisper-stt-worker",
            WorkerSupervisorPolicy::default(),
            Duration::from_millis(DEFAULT_WHISPER_TIMEOUT_MS + 5_000),
        );
        Self {
            models_dir,
            loaded: Arc::new(Mutex::new(None)),
            worker_bin,
            worker: Arc::new(Mutex::new(worker)),
            worker_loaded_model: Arc::new(Mutex::new(None)),
            inference_lock: Arc::new(Mutex::new(())),
            engine_state: Arc::new(Mutex::new(WhisperEngineState::Unavailable)),
        }
    }

    #[must_use]
    pub const fn is_isolated(&self) -> bool {
        self.worker_bin.is_some()
    }

    #[must_use]
    pub fn worker_health(&self) -> WorkerHealthSnapshot {
        self.worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .health()
    }

    #[must_use]
    pub fn worker_pid(&self) -> Option<u32> {
        self.worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .worker_pid()
    }

    /// Sends a lightweight `ping` healthcheck to the isolated Whisper worker subprocess,
    /// spawning it if not yet running.
    pub fn ping_worker(&self) -> AppResult<()> {
        let resp = self.send_worker_request(&WhisperWorkerRequest::Ping, Duration::from_secs(5))?;
        if resp.ok {
            Ok(())
        } else {
            Err(AppError::service_unavailable(
                resp.error
                    .unwrap_or_else(|| "Whisper worker ping falhou".to_owned()),
            ))
        }
    }

    fn send_worker_request(
        &self,
        req: &WhisperWorkerRequest,
        timeout: Duration,
    ) -> AppResult<WhisperWorkerResponse> {
        let bin = self
            .worker_bin
            .as_ref()
            .ok_or_else(|| AppError::internal("Whisper worker binary não configurado"))?;
        let mut worker = self
            .worker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        worker.ensure_started(|| {
            let mut cmd = Command::new(bin);
            cmd.arg("--whisper-worker");
            cmd
        })?;
        match worker.request::<_, WhisperWorkerResponse>(req, Some(timeout)) {
            Ok(resp) => Ok(resp),
            Err(err) => {
                // Worker crashed or timed out; clear tracked loaded model so next call reloads cleanly.
                let mut loaded = self
                    .worker_loaded_model
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *loaded = None;
                self.set_engine_state(WhisperEngineState::Failed(err.to_string()));
                Err(err)
            }
        }
    }

    #[must_use]
    pub fn engine_state(&self) -> WhisperEngineState {
        self.engine_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_engine_state(&self, next: WhisperEngineState) {
        let mut guard = self
            .engine_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = next;
    }

    #[must_use]
    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    #[must_use]
    pub fn resolve_model_path(&self, model_id: &str) -> PathBuf {
        let path = PathBuf::from(model_id);
        if path.is_absolute() {
            return path;
        }
        self.models_dir.join(model_id)
    }

    /// Returns `true` if `model_id` is currently loaded and resident in memory.
    #[must_use]
    pub fn is_model_loaded(&self, model_id: &str) -> bool {
        if self.worker_bin.is_some() {
            let guard = self
                .worker_loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return guard.as_deref() == Some(model_id);
        }
        let guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(|m| m.model_id == model_id)
    }

    /// Returns the ID of the currently resident model, if any.
    #[must_use]
    pub fn loaded_model_id(&self) -> Option<String> {
        if self.worker_bin.is_some() {
            return self
                .worker_loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
        }
        let guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().map(|m| m.model_id.clone())
    }

    /// Unloads the resident model from memory (e.g., when switching providers).
    pub fn unload(&self) {
        if self.worker_bin.is_some() {
            let is_running = self
                .worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_running();
            if is_running {
                let _ =
                    self.send_worker_request(&WhisperWorkerRequest::Unload, Duration::from_secs(5));
            }
            let mut loaded = self
                .worker_loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *loaded = None;
            self.set_engine_state(WhisperEngineState::Unavailable);
            return;
        }
        let mut guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(prev) = guard.take() {
            tracing::info!(
                target: "soundbot::voice::whisper",
                model = %prev.model_id,
                path = %prev.model_path.display(),
                "unloaded Whisper GGML model from persistent memory"
            );
        }
        self.set_engine_state(WhisperEngineState::Unavailable);
    }

    /// Probes availability and lifecycle state of the offline Whisper engine for `model_id`.
    /// Distinguishes installed/validated files from loaded/operational native contexts and
    /// surfaces previous initialization failures honestly.
    #[must_use]
    pub fn probe(&self, model_id: &str) -> VoiceProvider {
        let target = if model_id.trim().is_empty() {
            DEFAULT_WHISPER_MODEL
        } else {
            model_id.trim()
        };
        let path = self.resolve_model_path(target);
        let file_exists = path.is_file();
        let valid_header = file_exists && is_valid_ggml_file(&path);
        let resident = self.is_model_loaded(target);
        let current_state = self.engine_state();

        let effective_state = if !file_exists {
            WhisperEngineState::Unavailable
        } else if !valid_header {
            WhisperEngineState::Failed(format!(
                "Arquivo GGML inválido ou corrompido em {}",
                path.display()
            ))
        } else if let WhisperEngineState::Failed(ref msg) = current_state {
            WhisperEngineState::Failed(msg.clone())
        } else if resident {
            if matches!(current_state, WhisperEngineState::Operational) {
                WhisperEngineState::Operational
            } else {
                WhisperEngineState::Loaded
            }
        } else {
            WhisperEngineState::Validated
        };

        let (available, error) = match &effective_state {
            WhisperEngineState::Validated
            | WhisperEngineState::Loaded
            | WhisperEngineState::Operational => (true, None),
            WhisperEngineState::Installed => (
                false,
                Some(format!(
                    "Modelo Whisper '{target}' instalado mas ainda não validado."
                )),
            ),
            WhisperEngineState::Unavailable => (
                false,
                Some(format!(
                    "Modelo Whisper '{target}' não instalado em {}. Instale-o em /voice-models.",
                    path.display()
                )),
            ),
            WhisperEngineState::Failed(msg) => (false, Some(msg.clone())),
        };

        VoiceProvider {
            id: "whisper".to_owned(),
            name: format!(
                "Whisper Offline ({target} · {})",
                effective_state.as_label()
            ),
            kind: "stt".to_owned(),
            available,
            latency_ms: None,
            error,
        }
    }

    fn validate_model_file(&self, model_id: &str, model_path: &Path) -> AppResult<u64> {
        if !model_path.is_file() {
            let msg = format!(
                "Modelo Whisper '{model_id}' não encontrado em {}",
                model_path.display()
            );
            self.set_engine_state(WhisperEngineState::Unavailable);
            return Err(AppError::service_unavailable(msg));
        }
        self.set_engine_state(WhisperEngineState::Installed);
        let file_size_bytes = std::fs::metadata(model_path).map_or(0, |m| m.len());
        if !is_valid_ggml_file(model_path) {
            let msg = format!(
                "Arquivo de modelo Whisper '{}' inválido ou corrompido ({} bytes)",
                model_path.display(),
                file_size_bytes
            );
            self.set_engine_state(WhisperEngineState::Failed(msg.clone()));
            return Err(AppError::service_unavailable(msg));
        }
        self.set_engine_state(WhisperEngineState::Validated);
        Ok(file_size_bytes)
    }

    /// Validates and loads `model_id` into persistent memory (handling model switching cleanly).
    pub fn preload_model(&self, model_id: &str) -> AppResult<()> {
        let _infer_guard = self
            .inference_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let model_path = self.resolve_model_path(model_id);
        if self.worker_bin.is_some() {
            self.validate_model_file(model_id, &model_path)?;
            let resp = self.send_worker_request(
                &WhisperWorkerRequest::Load {
                    model_id: model_id.to_owned(),
                    model_path: model_path.to_string_lossy().into_owned(),
                },
                Duration::from_secs(60),
            )?;
            if !resp.ok {
                let msg = resp
                    .error
                    .unwrap_or_else(|| format!("Falha ao carregar modelo Whisper '{model_id}'"));
                self.set_engine_state(WhisperEngineState::Failed(msg.clone()));
                return Err(AppError::service_unavailable(msg));
            }
            let mut loaded = self
                .worker_loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *loaded = Some(model_id.to_owned());
            self.set_engine_state(WhisperEngineState::Loaded);
            return Ok(());
        }
        let mut loaded_guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.ensure_model_loaded(&mut loaded_guard, model_id, &model_path)
    }

    #[allow(clippy::too_many_lines)]
    fn ensure_model_loaded(
        &self,
        loaded_guard: &mut Option<LoadedWhisper>,
        model_id: &str,
        model_path: &Path,
    ) -> AppResult<()> {
        let needs_load = loaded_guard
            .as_ref()
            .is_none_or(|m| m.model_path != model_path);
        if !needs_load {
            return Ok(());
        }

        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %model_id,
            path = %model_path.display(),
            "starting Whisper GGML model validation"
        );
        if !model_path.is_file() {
            let msg = format!(
                "Modelo Whisper '{model_id}' não encontrado em {}",
                model_path.display()
            );
            self.set_engine_state(WhisperEngineState::Unavailable);
            tracing::warn!(
                target: "soundbot::voice::whisper",
                model = %model_id,
                path = %model_path.display(),
                "Whisper model file missing"
            );
            return Err(AppError::service_unavailable(msg));
        }

        self.set_engine_state(WhisperEngineState::Installed);
        let file_size_bytes = std::fs::metadata(model_path).map_or(0, |m| m.len());
        if !is_valid_ggml_file(model_path) {
            let msg = format!(
                "Arquivo de modelo Whisper '{}' inválido ou corrompido ({} bytes)",
                model_path.display(),
                file_size_bytes
            );
            self.set_engine_state(WhisperEngineState::Failed(msg.clone()));
            tracing::error!(
                target: "soundbot::voice::whisper",
                model = %model_id,
                path = %model_path.display(),
                file_size_bytes,
                "Whisper GGML header/size validation failed"
            );
            return Err(AppError::service_unavailable(msg));
        }
        self.set_engine_state(WhisperEngineState::Validated);
        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %model_id,
            path = %model_path.display(),
            file_size_bytes,
            "Whisper GGML model validated successfully"
        );

        if let Some(prev) = loaded_guard.take() {
            tracing::info!(
                target: "soundbot::voice::whisper",
                previous_model = %prev.model_id,
                next_model = %model_id,
                "switching resident Whisper model; releasing previous context"
            );
        }

        let load_started = Instant::now();
        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %model_id,
            path = %model_path.display(),
            file_size_bytes,
            arch = std::env::consts::ARCH,
            "initializing native WhisperContext (flushing logs before FFI call)"
        );
        flush_stdio();

        let mut ctx_params = WhisperContextParameters::default();
        ctx_params.use_gpu(false);
        let path_str = model_path.to_str().ok_or_else(|| {
            AppError::bad_request("Caminho do modelo Whisper contém UTF-8 inválido")
        })?;
        let ctx = WhisperContext::new_with_params(path_str, ctx_params).map_err(|err| {
            let msg = format!("Falha ao carregar modelo Whisper '{model_id}': {err}");
            self.set_engine_state(WhisperEngineState::Failed(msg.clone()));
            tracing::error!(
                target: "soundbot::voice::whisper",
                model = %model_id,
                path = %model_path.display(),
                elapsed_ms = u64::try_from(load_started.elapsed().as_millis()).unwrap_or(0),
                error = %err,
                "native WhisperContext initialization failed"
            );
            AppError::service_unavailable(msg)
        })?;

        let load_ms = u64::try_from(load_started.elapsed().as_millis()).unwrap_or(0);
        *loaded_guard = Some(LoadedWhisper {
            model_id: model_id.to_owned(),
            model_path: model_path.to_path_buf(),
            ctx,
        });
        self.set_engine_state(WhisperEngineState::Loaded);
        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %model_id,
            file_size_bytes,
            load_ms,
            "Whisper GGML model loaded into persistent memory"
        );
        Ok(())
    }

    /// Transcribes a 16 kHz mono signed 16-bit PCM utterance offline using `whisper-rs`.
    /// Must be invoked on a blocking worker thread (`tokio::task::spawn_blocking`), never
    /// directly on the async runtime or audio loop.
    #[allow(clippy::too_many_lines)]
    pub fn transcribe_pcm(
        &self,
        pcm_16k_mono: &[i16],
        opts: &WhisperTranscribeOptions,
    ) -> AppResult<RecognitionHypothesis> {
        if pcm_16k_mono.is_empty() || is_near_silence(pcm_16k_mono) {
            return Ok(RecognitionHypothesis {
                text: String::new(),
                confidence: 0.0,
                latency_ms: 0,
            });
        }

        let _infer_guard = self
            .inference_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let started = Instant::now();
        let model_path = self.resolve_model_path(&opts.model_id);

        if self.worker_bin.is_some() {
            self.validate_model_file(&opts.model_id, &model_path)?;
            let mut pcm_bytes = Vec::with_capacity(pcm_16k_mono.len() * 2);
            for sample in pcm_16k_mono {
                pcm_bytes.extend_from_slice(&sample.to_le_bytes());
            }
            let pcm_b64 = base64::engine::general_purpose::STANDARD.encode(&pcm_bytes);
            let timeout = Duration::from_millis(opts.timeout_ms.max(2_000) + 5_000);
            let resp = self.send_worker_request(
                &WhisperWorkerRequest::Transcribe {
                    model_id: opts.model_id.clone(),
                    model_path: model_path.to_string_lossy().into_owned(),
                    language: opts.language.clone(),
                    threads: opts.threads.clamp(1, 8),
                    timeout_ms: opts.timeout_ms,
                    initial_prompt: opts.initial_prompt.clone(),
                    pcm_b64,
                },
                timeout,
            )?;
            if !resp.ok {
                let msg = resp
                    .error
                    .unwrap_or_else(|| "Falha na inferência isolada do Whisper".to_owned());
                return Err(AppError::service_unavailable(msg));
            }
            let mut loaded = self
                .worker_loaded_model
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *loaded = Some(opts.model_id.clone());
            self.set_engine_state(WhisperEngineState::Operational);
            let text = resp.text.unwrap_or_default();
            let confidence = resp
                .confidence
                .unwrap_or(if text.is_empty() { 0.0 } else { 0.90 });
            let latency_ms = resp
                .latency_ms
                .unwrap_or_else(|| i64::try_from(started.elapsed().as_millis()).unwrap_or(0));
            return Ok(RecognitionHypothesis {
                text,
                confidence,
                latency_ms,
            });
        }

        let samples_f32 = pcm_i16_to_f32(pcm_16k_mono);
        let audio_duration_ms = (pcm_16k_mono.len() * 1000) / 16_000;

        let mut loaded_guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.ensure_model_loaded(&mut loaded_guard, &opts.model_id, &model_path)?;

        let loaded = loaded_guard
            .as_ref()
            .ok_or_else(|| AppError::internal("WhisperContext ausente após carregamento"))?;

        let threads = opts.threads.clamp(1, 8);
        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %opts.model_id,
            language = %opts.language,
            threads,
            audio_duration_ms,
            sample_rate = 16_000,
            timeout_ms = opts.timeout_ms,
            "starting Whisper native inference"
        );
        flush_stdio();

        let infer_started = Instant::now();
        let raw_text = match run_whisper_full(&loaded.ctx, &samples_f32, opts) {
            Ok(text) => {
                self.set_engine_state(WhisperEngineState::Operational);
                text
            }
            Err(err) => {
                tracing::warn!(
                    target: "soundbot::voice::whisper",
                    model = %opts.model_id,
                    threads,
                    audio_duration_ms,
                    infer_ms = u64::try_from(infer_started.elapsed().as_millis()).unwrap_or(0),
                    error = %err,
                    "Whisper native inference failed or timed out"
                );
                return Err(err);
            }
        };

        let cleaned = sanitize_whisper_transcript(&raw_text);
        let infer_ms = u64::try_from(infer_started.elapsed().as_millis()).unwrap_or(0);
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        let confidence = if cleaned.is_empty() { 0.0 } else { 0.90 };
        tracing::info!(
            target: "soundbot::voice::whisper",
            model = %opts.model_id,
            threads,
            audio_duration_ms,
            infer_ms,
            total_latency_ms = latency_ms,
            has_text = !cleaned.is_empty(),
            "Whisper native inference completed"
        );

        Ok(RecognitionHypothesis {
            text: cleaned,
            confidence,
            latency_ms,
        })
    }
}

fn run_whisper_full(
    ctx: &WhisperContext,
    samples_f32: &[f32],
    opts: &WhisperTranscribeOptions,
) -> AppResult<String> {
    let mut state = ctx.create_state().map_err(|err| {
        AppError::service_unavailable(format!("Falha ao criar estado Whisper: {err}"))
    })?;

    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_n_threads(i32::from(opts.threads.clamp(1, 8)));
    params.set_translate(false);
    params.set_no_context(true);
    params.set_single_segment(false);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);

    let normalized_lang = normalize_whisper_language(&opts.language);
    params.set_language(normalized_lang.as_deref());

    if let Some(ref prompt) = opts.initial_prompt {
        let trimmed = prompt.trim();
        if !trimmed.is_empty() {
            params.set_initial_prompt(trimmed);
        }
    }

    let timeout = Duration::from_millis(opts.timeout_ms.max(1_000));
    let deadline = Instant::now() + timeout;
    params.set_abort_callback_safe(move || Instant::now() >= deadline);

    state.full(params, samples_f32).map_err(|err| {
        if Instant::now() >= deadline {
            AppError::service_unavailable(format!(
                "Timeout na transcrição Whisper após {} ms",
                opts.timeout_ms
            ))
        } else {
            AppError::service_unavailable(format!("Erro na inferência Whisper: {err}"))
        }
    })?;

    if Instant::now() >= deadline {
        return Err(AppError::service_unavailable(format!(
            "Timeout na transcrição Whisper após {} ms",
            opts.timeout_ms
        )));
    }

    let mut raw_text = String::new();
    for segment in state.as_iter() {
        // Filter segments with high no-speech probability (silence/noise hallucinations).
        if segment.no_speech_probability() >= 0.75 {
            continue;
        }
        if let Ok(seg_str) = segment.to_str() {
            let trimmed = seg_str.trim();
            if trimmed.is_empty() || is_repetitive_hallucination(trimmed) {
                continue;
            }
            if !raw_text.is_empty() {
                raw_text.push(' ');
            }
            raw_text.push_str(trimmed);
        }
    }
    if is_repetitive_hallucination(&raw_text) {
        return Ok(String::new());
    }
    Ok(raw_text)
}

/// Detects common Whisper silence/noise repetition loops (e.g., the same 2–5 word phrase
/// repeated 3+ consecutive times) so hallucinated loops never reach the trigger engine.
#[must_use]
pub fn is_repetitive_hallucination(text: &str) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < 6 {
        return false;
    }
    for n in 2..=5 {
        if words.len() < n * 3 {
            continue;
        }
        for start in 0..=words.len() - n * 3 {
            let pat = &words[start..start + n];
            if words[start + n..start + n * 2] == *pat
                && words[start + n * 2..start + n * 3] == *pat
            {
                return true;
            }
        }
    }
    false
}

/// Pure-domain [`SttProvider`] adapter backed by `whisper-rs` (`WhisperRecognizer`).
pub struct WhisperSttProvider {
    recognizer: Arc<WhisperRecognizer>,
    default_model_id: String,
}

impl WhisperSttProvider {
    #[must_use]
    pub fn new(recognizer: Arc<WhisperRecognizer>, default_model_id: impl Into<String>) -> Self {
        Self {
            recognizer,
            default_model_id: default_model_id.into(),
        }
    }
}

impl SttProvider for WhisperSttProvider {
    fn id(&self) -> &'static str {
        "whisper"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: true,
            commercial_opt_in: false,
            languages: vec!["auto".to_owned(), "pt".to_owned(), "en".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        let state = match self.recognizer.engine_state() {
            WhisperEngineState::Operational => ProviderLifecycleState::Operational,
            WhisperEngineState::Loaded | WhisperEngineState::Validated => {
                ProviderLifecycleState::Initialized
            }
            WhisperEngineState::Installed => ProviderLifecycleState::Configured,
            WhisperEngineState::Unavailable => ProviderLifecycleState::Unavailable,
            WhisperEngineState::Failed(_) => ProviderLifecycleState::Failed,
        };
        let probe = self.recognizer.probe(&self.default_model_id);
        ProviderHealth {
            provider_id: "whisper".to_owned(),
            display_name: "Whisper.cpp Offline STT".to_owned(),
            category: ProviderCategory::Stt,
            state: if probe.available && state == ProviderLifecycleState::Unavailable {
                ProviderLifecycleState::Configured
            } else {
                state
            },
            capabilities: self.capabilities(),
            latency_ms: probe.latency_ms,
            detail: Some(format!("default_model={}", self.default_model_id)),
            last_error: probe.error,
        }
    }

    fn transcribe(&self, req: &TranscriptionRequest) -> Result<TranscriptionResult, VoiceError> {
        let model_id = if req.model_id.trim().is_empty() {
            self.default_model_id.clone()
        } else {
            req.model_id.clone()
        };
        let opts = WhisperTranscribeOptions {
            model_id,
            language: req.language.clone(),
            threads: req.threads,
            timeout_ms: req.timeout_ms,
            initial_prompt: req.initial_prompt.clone(),
        };
        let hyp = self
            .recognizer
            .transcribe_pcm(&req.audio.samples_i16, &opts)
            .map_err(|err| VoiceError::recoverable("whisper", err.to_string()))?;
        Ok(TranscriptionResult {
            provider_id: "whisper".to_owned(),
            text: hyp.text,
            // Whisper.cpp does not emit a universal calibrated confidence score; return None
            // rather than fabricating an artificial universal confidence across engines.
            confidence: None,
            language_detected: normalize_whisper_language(&req.language),
            latency_ms: hyp.latency_ms,
        })
    }
}

/// Converts 16 kHz signed 16-bit PCM samples to normalized `f32` in `[-1.0, 1.0]`.
#[must_use]
pub fn pcm_i16_to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| f32::from(s) / 32_768.0).collect()
}

/// Maps UI language values (`"auto"`, `"pt-BR"`, `"en-US"`, `"es-ES"`, `"pt"`) to
/// Whisper ISO-639-1 language codes (`None` = automatic language detection).
#[must_use]
pub fn normalize_whisper_language(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" {
        return None;
    }
    let primary = trimmed.split(['-', '_']).next().unwrap_or("");
    (!primary.is_empty()).then(|| primary.to_owned())
}

/// Validates that a file on disk is a non-trivial Whisper GGML binary (checks minimum size
/// and the `ggml` / `lmgg` 4-byte magic header).
#[must_use]
pub fn is_valid_ggml_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < 1024 {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if std::io::Read::read_exact(&mut file, &mut magic).is_err() {
        return false;
    }
    // Whisper.cpp GGML magic is 0x67676d6c ("lmgg" LE or "ggml" BE).
    magic == *b"lmgg" || magic == *b"ggml"
}

/// Filters out spurious Whisper silence hallucinations (e.g. `[BLANK_AUDIO]`, `(música)`,
/// `[music]`, pure punctuation) while preserving real multilingual commands and song titles.
#[must_use]
pub fn sanitize_whisper_transcript(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "[blank_audio]"
            | "[silence]"
            | "[music]"
            | "[música]"
            | "(music)"
            | "(música)"
            | "(silence)"
            | "(silêncio)"
            | "obrigado."
            | "obrigado"
            | "thank you."
            | "thank you"
    ) && trimmed.starts_with(['[', '('])
    {
        return String::new();
    }

    // Strip bracketed/parenthesized non-speech tags like "[BLANK_AUDIO]" or "(música)".
    let mut out = String::with_capacity(trimmed.len());
    let mut in_bracket = false;
    let mut in_paren = false;
    for ch in trimmed.chars() {
        match ch {
            '[' => in_bracket = true,
            ']' => in_bracket = false,
            '(' => in_paren = true,
            ')' => in_paren = false,
            _ if !in_bracket && !in_paren => out.push(ch),
            _ => {}
        }
    }

    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if !collapsed.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    collapsed
}

#[must_use]
pub fn is_near_silence(pcm: &[i16]) -> bool {
    let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    peak < 120
}

/// Entry point for the isolated persistent Whisper worker subprocess (`soundbot-server --whisper-worker`).
///
/// Communicates via line-delimited JSON (NDJSON) on stdin/stdout, keeping `WhisperContext` resident
/// in worker memory across requests so native FFI failures (`SIGILL`, `SIGSEGV`, `SIGABRT`, OOM)
/// are strictly contained to this child process and never crash the main backend.
pub fn run_whisper_worker_stdio() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut loaded: Option<LoadedWhisper> = None;

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<WhisperWorkerRequest>(trimmed) {
            Ok(req) => handle_whisper_worker_request(&mut loaded, req),
            Err(err) => WhisperWorkerResponse {
                ok: false,
                loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
                text: None,
                confidence: None,
                latency_ms: None,
                error: Some(format!("JSON inválido no worker Whisper: {err}")),
            },
        };
        if let Ok(json) = serde_json::to_string(&resp)
            && (writeln!(out, "{json}").is_err() || out.flush().is_err())
        {
            break;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn handle_whisper_worker_request(
    loaded: &mut Option<LoadedWhisper>,
    req: WhisperWorkerRequest,
) -> WhisperWorkerResponse {
    match req {
        WhisperWorkerRequest::Ping => WhisperWorkerResponse {
            ok: true,
            loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
            text: None,
            confidence: None,
            latency_ms: Some(0),
            error: None,
        },
        WhisperWorkerRequest::Unload => {
            *loaded = None;
            WhisperWorkerResponse {
                ok: true,
                loaded_model_id: None,
                text: None,
                confidence: None,
                latency_ms: Some(0),
                error: None,
            }
        }
        WhisperWorkerRequest::Load {
            model_id,
            model_path,
        } => {
            let started = Instant::now();
            match ensure_worker_model_loaded(loaded, &model_id, Path::new(&model_path)) {
                Ok(()) => WhisperWorkerResponse {
                    ok: true,
                    loaded_model_id: Some(model_id),
                    text: None,
                    confidence: None,
                    latency_ms: Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(0)),
                    error: None,
                },
                Err(err) => WhisperWorkerResponse {
                    ok: false,
                    loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
                    text: None,
                    confidence: None,
                    latency_ms: Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(0)),
                    error: Some(err.to_string()),
                },
            }
        }
        WhisperWorkerRequest::Transcribe {
            model_id,
            model_path,
            language,
            threads,
            timeout_ms,
            initial_prompt,
            pcm_b64,
        } => {
            let started = Instant::now();
            let raw_bytes = match base64::engine::general_purpose::STANDARD.decode(&pcm_b64) {
                Ok(b) => b,
                Err(err) => {
                    return WhisperWorkerResponse {
                        ok: false,
                        loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
                        text: None,
                        confidence: None,
                        latency_ms: Some(0),
                        error: Some(format!("PCM base64 inválido: {err}")),
                    };
                }
            };
            let pcm: Vec<i16> = raw_bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c))
                .collect();
            if pcm.is_empty() || is_near_silence(&pcm) {
                return WhisperWorkerResponse {
                    ok: true,
                    loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
                    text: Some(String::new()),
                    confidence: Some(0.0),
                    latency_ms: Some(0),
                    error: None,
                };
            }
            if let Err(err) = ensure_worker_model_loaded(loaded, &model_id, Path::new(&model_path))
            {
                return WhisperWorkerResponse {
                    ok: false,
                    loaded_model_id: loaded.as_ref().map(|m| m.model_id.clone()),
                    text: None,
                    confidence: None,
                    latency_ms: Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(0)),
                    error: Some(err.to_string()),
                };
            }
            let Some(ref active) = *loaded else {
                return WhisperWorkerResponse {
                    ok: false,
                    loaded_model_id: None,
                    text: None,
                    confidence: None,
                    latency_ms: Some(0),
                    error: Some("WhisperContext ausente no worker".to_owned()),
                };
            };
            let samples_f32 = pcm_i16_to_f32(&pcm);
            let opts = WhisperTranscribeOptions {
                model_id: model_id.clone(),
                language,
                threads: threads.clamp(1, 8),
                timeout_ms,
                initial_prompt,
            };
            match run_whisper_full(&active.ctx, &samples_f32, &opts) {
                Ok(raw_text) => {
                    let cleaned = sanitize_whisper_transcript(&raw_text);
                    let confidence = if cleaned.is_empty() { 0.0 } else { 0.90 };
                    WhisperWorkerResponse {
                        ok: true,
                        loaded_model_id: Some(model_id),
                        text: Some(cleaned),
                        confidence: Some(confidence),
                        latency_ms: Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(0)),
                        error: None,
                    }
                }
                Err(err) => WhisperWorkerResponse {
                    ok: false,
                    loaded_model_id: Some(model_id),
                    text: None,
                    confidence: None,
                    latency_ms: Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(0)),
                    error: Some(err.to_string()),
                },
            }
        }
    }
}

fn ensure_worker_model_loaded(
    loaded: &mut Option<LoadedWhisper>,
    model_id: &str,
    model_path: &Path,
) -> AppResult<()> {
    if loaded.as_ref().is_some_and(|m| m.model_path == model_path) {
        return Ok(());
    }
    if !model_path.is_file() || !is_valid_ggml_file(model_path) {
        return Err(AppError::service_unavailable(format!(
            "Modelo Whisper '{model_id}' ausente ou inválido em {}",
            model_path.display()
        )));
    }
    let mut ctx_params = WhisperContextParameters::default();
    ctx_params.use_gpu(false);
    let path_str = model_path
        .to_str()
        .ok_or_else(|| AppError::bad_request("Caminho do modelo Whisper contém UTF-8 inválido"))?;
    let ctx = WhisperContext::new_with_params(path_str, ctx_params).map_err(|err| {
        AppError::service_unavailable(format!(
            "Falha ao carregar modelo Whisper '{model_id}': {err}"
        ))
    })?;
    *loaded = Some(LoadedWhisper {
        model_id: model_id.to_owned(),
        model_path: model_path.to_path_buf(),
        ctx,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_whisper_languages_and_sanitizes_spurious_tags() {
        assert_eq!(normalize_whisper_language("auto"), None);
        assert_eq!(normalize_whisper_language(""), None);
        assert_eq!(normalize_whisper_language("pt-BR"), Some("pt".to_owned()));
        assert_eq!(normalize_whisper_language("en-US"), Some("en".to_owned()));
        assert_eq!(normalize_whisper_language("es"), Some("es".to_owned()));

        assert_eq!(sanitize_whisper_transcript("[BLANK_AUDIO]"), "");
        assert_eq!(sanitize_whisper_transcript("   (música)  "), "");
        assert_eq!(sanitize_whisper_transcript("..."), "");
        assert_eq!(
            sanitize_whisper_transcript("Toca Bohemian Rhapsody [music]"),
            "Toca Bohemian Rhapsody"
        );
        assert_eq!(
            sanitize_whisper_transcript("Toca música do Linkin Park"),
            "Toca música do Linkin Park"
        );
    }

    #[test]
    fn validates_ggml_magic_header_and_rejects_corrupt_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bad_small = dir.path().join("tiny.bin");
        std::fs::write(&bad_small, b"lmgg").expect("write small");
        assert!(!is_valid_ggml_file(&bad_small));

        let bad_magic = dir.path().join("bad.bin");
        std::fs::write(&bad_magic, vec![0u8; 2048]).expect("write bad magic");
        assert!(!is_valid_ggml_file(&bad_magic));

        let good = dir.path().join("ggml-base-q5_1.bin");
        let mut bytes = b"lmgg".to_vec();
        bytes.resize(2048, 0);
        std::fs::write(&good, bytes).expect("write good");
        assert!(is_valid_ggml_file(&good));
    }

    #[test]
    fn silence_and_missing_model_behave_safely() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rec = WhisperRecognizer::new(dir.path().to_path_buf());
        let opts = WhisperTranscribeOptions::default();

        // Pure silence returns empty hypothesis without attempting model load.
        let silent = vec![0i16; 16_000];
        let hyp = rec.transcribe_pcm(&silent, &opts).expect("silence ok");
        assert_eq!(hyp.text, "");
        assert!((hyp.confidence - 0.0).abs() < f64::EPSILON);

        // Non-silent audio with missing model returns explicit service_unavailable error.
        let loud = vec![10_000i16; 1_600];
        assert!(rec.transcribe_pcm(&loud, &opts).is_err());

        // Probe reports unavailable honestly.
        let probe = rec.probe(DEFAULT_WHISPER_MODEL);
        assert!(!probe.available);
        assert!(probe.error.is_some());
        assert_eq!(rec.engine_state(), WhisperEngineState::Unavailable);

        // Corrupt GGML file transitions engine state to Failed and probe reports unavailable.
        let corrupt = dir.path().join("ggml-corrupt.bin");
        std::fs::write(&corrupt, vec![0u8; 4096]).expect("write corrupt");
        let corrupt_opts = WhisperTranscribeOptions {
            model_id: "ggml-corrupt.bin".to_owned(),
            ..WhisperTranscribeOptions::default()
        };
        assert!(rec.transcribe_pcm(&loud, &corrupt_opts).is_err());
        assert!(matches!(rec.engine_state(), WhisperEngineState::Failed(_)));
        let failed_probe = rec.probe("ggml-corrupt.bin");
        assert!(!failed_probe.available);
        assert!(failed_probe.name.contains("falha"));

        // Unload resets state cleanly.
        rec.unload();
        assert_eq!(rec.engine_state(), WhisperEngineState::Unavailable);
    }
}
