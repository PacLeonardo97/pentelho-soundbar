use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::domain::voice::ports::{RecognitionHypothesis, VoiceProvider};
use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_WHISPER_MODEL: &str = "ggml-base-q5_1.bin";
pub const DEFAULT_WHISPER_THREADS: u8 = 2;
pub const DEFAULT_WHISPER_TIMEOUT_MS: u64 = 12_000;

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

/// Persistent, offline CPU Whisper recognizer backed by `whisper-rs` (`whisper.cpp`).
///
/// - Keeps the active GGML model loaded in memory across transcriptions (never reloads per utterance).
/// - Serializes inference through a dedicated mutex so CPU usage on Raspberry Pi 5 remains bounded.
/// - Always runs in transcription mode (`translate = false`) to preserve mixed Portuguese + English
///   music/artist names.
#[derive(Clone)]
pub struct WhisperRecognizer {
    models_dir: PathBuf,
    loaded: Arc<Mutex<Option<LoadedWhisper>>>,
    inference_lock: Arc<Mutex<()>>,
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
        Self {
            models_dir,
            loaded: Arc::new(Mutex::new(None)),
            inference_lock: Arc::new(Mutex::new(())),
        }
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
        let guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().is_some_and(|m| m.model_id == model_id)
    }

    /// Returns the ID of the currently resident model, if any.
    #[must_use]
    pub fn loaded_model_id(&self) -> Option<String> {
        let guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.as_ref().map(|m| m.model_id.clone())
    }

    /// Unloads the resident model from memory (e.g., when switching providers).
    pub fn unload(&self) {
        let mut guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }

    /// Probes availability of the offline Whisper engine for `model_id`.
    #[must_use]
    pub fn probe(&self, model_id: &str) -> VoiceProvider {
        let target = if model_id.trim().is_empty() {
            DEFAULT_WHISPER_MODEL
        } else {
            model_id.trim()
        };
        let path = self.resolve_model_path(target);
        let exists = path.is_file() && is_valid_ggml_file(&path);
        let resident = self.is_model_loaded(target);

        let (available, error) = if exists {
            (true, None)
        } else {
            (
                false,
                Some(format!(
                    "Modelo Whisper '{target}' não instalado em {}. Instale-o em /voice-models.",
                    path.display()
                )),
            )
        };

        let suffix = if resident { " · carregado" } else { "" };
        VoiceProvider {
            id: "whisper".to_owned(),
            name: format!("Whisper Offline ({target}{suffix})"),
            kind: "stt".to_owned(),
            available,
            latency_ms: None,
            error,
        }
    }

    /// Transcribes a 16 kHz mono signed 16-bit PCM utterance offline using `whisper-rs`.
    /// Must be invoked on a blocking worker thread (`tokio::task::spawn_blocking`), never
    /// directly on the async runtime or audio loop.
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
        if !model_path.is_file() {
            return Err(AppError::service_unavailable(format!(
                "Modelo Whisper '{}' não encontrado em {}",
                opts.model_id,
                model_path.display()
            )));
        }
        if !is_valid_ggml_file(&model_path) {
            return Err(AppError::service_unavailable(format!(
                "Arquivo de modelo Whisper '{}' inválido ou corrompido",
                model_path.display()
            )));
        }

        // Convert s16le 16 kHz mono PCM to normalized f32 [-1.0, 1.0].
        let samples_f32 = pcm_i16_to_f32(pcm_16k_mono);

        let mut loaded_guard = self
            .loaded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let needs_load = loaded_guard
            .as_ref()
            .is_none_or(|m| m.model_path != model_path);
        if needs_load {
            tracing::info!(
                model = %opts.model_id,
                path = %model_path.display(),
                "loading offline Whisper GGML model into persistent memory"
            );
            let mut ctx_params = WhisperContextParameters::default();
            ctx_params.use_gpu(false);
            let path_str = model_path.to_str().ok_or_else(|| {
                AppError::bad_request("Caminho do modelo Whisper contém UTF-8 inválido")
            })?;
            let ctx = WhisperContext::new_with_params(path_str, ctx_params).map_err(|err| {
                AppError::service_unavailable(format!(
                    "Falha ao carregar modelo Whisper '{}': {err}",
                    opts.model_id
                ))
            })?;
            *loaded_guard = Some(LoadedWhisper {
                model_id: opts.model_id.clone(),
                model_path,
                ctx,
            });
        }

        let loaded = loaded_guard
            .as_ref()
            .ok_or_else(|| AppError::internal("WhisperContext ausente após carregamento"))?;
        let raw_text = run_whisper_full(&loaded.ctx, &samples_f32, opts)?;

        let cleaned = sanitize_whisper_transcript(&raw_text);
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        let confidence = if cleaned.is_empty() { 0.0 } else { 0.90 };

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
        if let Ok(seg_str) = segment.to_str() {
            if !raw_text.is_empty() {
                raw_text.push(' ');
            }
            raw_text.push_str(seg_str.trim());
        }
    }
    Ok(raw_text)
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
    }
}
