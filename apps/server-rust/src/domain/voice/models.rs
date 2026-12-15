use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::bootstrap::{extract_zip_to_dir, is_espeak_available};
use crate::domain::voice::configuration::VoiceSettings;
use crate::domain::voice::ports::WhisperRuntime;
use crate::domain::voice::whisper::is_valid_ggml_file;
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

/// Live download/extraction progress for a voice model installation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceModelDownloadProgress {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub kind: String,
    /// One of: `resolving`, `downloading`, `extracting`, `completed`, `error`.
    pub status: String,
    pub percent: u8,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub stage: String,
    pub error: Option<String>,
    #[serde(default)]
    pub diagnostic: Option<crate::domain::voice::engine::VoiceError>,
}

/// Request payload to install an external voice model from `PiperHub`, `HuggingFace`, or Vosk URLs.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstallExternalVoiceModelRequest {
    /// Target provider: `"piper"` (default) or `"vosk"`.
    #[serde(default = "default_piper_provider")]
    pub provider: String,
    /// `PiperHub` model page URL, `HuggingFace` repo/file URL, or Vosk `.zip` URL.
    pub url: String,
    /// Optional explicit `.onnx.json` / `config.json` URL for Piper models.
    #[serde(default)]
    pub config_url: Option<String>,
    /// Optional custom model identifier (derived from filename/slug when omitted).
    #[serde(default)]
    pub model_id: Option<String>,
}

fn default_piper_provider() -> String {
    "piper".to_owned()
}

/// Metadata for a local offline STT (Vosk / Whisper) or TTS (Piper / eSpeak NG) voice model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceModelInfo {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub kind: String,
    pub language: String,
    pub description: String,
    pub size_label: String,
    pub installed: bool,
    pub removable: bool,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<VoiceModelDownloadProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_error: Option<String>,
}

/// Maximum size for a native KWS WAV template.
pub const MAX_KWS_MODEL_BYTES: usize = 10 * 1024 * 1024;

/// Validates acoustic features before atomically importing a native KWS WAV template.
pub fn import_kws_model_bytes(
    data_root: &Path,
    filename: &str,
    bytes: &[u8],
) -> AppResult<VoiceModelInfo> {
    static IMPORT_LOCK: Mutex<()> = Mutex::new(());
    let _import = IMPORT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let trimmed = filename.trim();
    if !is_valid_model_id(trimmed)
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(AppError::bad_request(
            "Nome de arquivo KWS inválido (use apenas letras, números, '-', '_' e '.')",
        ));
    }
    let ext = Path::new(trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let provider = match ext.as_deref() {
        Some("wav") => "native_kws",
        _ => {
            return Err(AppError::bad_request(
                "Formato de modelo KWS não executável neste runtime (use uma amostra .wav)",
            ));
        }
    };
    if bytes.is_empty() {
        return Err(AppError::bad_request("Arquivo de modelo KWS vazio"));
    }
    if bytes.len() > MAX_KWS_MODEL_BYTES {
        return Err(AppError::bad_request(
            "Arquivo de modelo KWS excede o limite de 10 MiB",
        ));
    }

    let (pcm, _) = crate::domain::voice::engine::parse_wav_to_canonical_16k_mono(bytes)
        .map_err(AppError::from)?;
    if crate::domain::voice::kws_native::extract_mfcc_frames(&pcm).len() < 8 {
        return Err(AppError::bad_request(
            "Amostra KWS sem fala suficiente para cadastrar a palavra de ativação",
        ));
    }
    let canonical = encode_kws_wav(&pcm)?;
    let bytes = canonical.as_slice();
    let kws_dir = data_root.join("models").join("kws");
    std::fs::create_dir_all(&kws_dir)?;
    let target = assert_scoped_path(&kws_dir, &kws_dir.join(trimmed))?;
    if !target.exists()
        && std::fs::read_dir(&kws_dir)?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            })
            .count()
            >= 64
    {
        return Err(AppError::bad_request(
            "Limite de 64 amostras KWS atingido. Remova uma amostra antes de importar.",
        ));
    }
    let tmp = assert_scoped_path(&kws_dir, &kws_dir.join(format!("{trimmed}.part")))?;
    std::fs::write(&tmp, bytes)?;
    if let Err(err) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }

    let kb = u32::try_from((bytes.len() as u64).div_ceil(1024)).unwrap_or(u32::MAX);
    let size_label = if kb >= 1024 {
        format!("{:.1} MB", f64::from(kb) / 1024.0)
    } else {
        format!("{kb} KB")
    };

    Ok(VoiceModelInfo {
        validation_error: None,
        id: trimmed.to_owned(),
        name: format!("KWS Custom ({trimmed})"),
        provider: provider.to_owned(),
        kind: "kws".to_owned(),
        language: "pt-BR".to_owned(),
        description: "Modelo customizado de Wake Word importado localmente.".to_owned(),
        size_label,
        installed: true,
        removable: true,
        active: false,
        loaded: false,
        download: None,
    })
}

fn encode_kws_wav(pcm: &[i16]) -> AppResult<Vec<u8>> {
    let mut canonical = Vec::with_capacity(44 + pcm.len() * 2);
    let data_len = u32::try_from(pcm.len() * 2)
        .map_err(|_| AppError::bad_request("Amostra KWS muito longa"))?;
    canonical.extend_from_slice(b"RIFF");
    canonical.extend_from_slice(&(36 + data_len).to_le_bytes());
    canonical.extend_from_slice(b"WAVEfmt ");
    canonical.extend_from_slice(&16_u32.to_le_bytes());
    canonical.extend_from_slice(&1_u16.to_le_bytes());
    canonical.extend_from_slice(&1_u16.to_le_bytes());
    canonical.extend_from_slice(&16000_u32.to_le_bytes());
    canonical.extend_from_slice(&32000_u32.to_le_bytes());
    canonical.extend_from_slice(&2_u16.to_le_bytes());
    canonical.extend_from_slice(&16_u16.to_le_bytes());
    canonical.extend_from_slice(b"data");
    canonical.extend_from_slice(&data_len.to_le_bytes());
    for sample in pcm {
        canonical.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(canonical)
}

struct CatalogEntry {
    id: &'static str,
    name: &'static str,
    provider: &'static str,
    kind: &'static str,
    language: &'static str,
    description: &'static str,
    size_label: &'static str,
    primary_url: &'static str,
    config_url: Option<&'static str>,
}

const ALLOWED_MODEL_HOSTS: &[&str] = &[
    "piperhub.org",
    "www.piperhub.org",
    "huggingface.co",
    "www.huggingface.co",
    "alphacephei.com",
    "www.alphacephei.com",
];

const MODEL_CATALOG: &[CatalogEntry] = &[
    // --- Vosk STT (Offline) ---
    CatalogEntry {
        id: "vosk-model-small-pt-0.3",
        name: "Vosk Português Pequeno (0.3)",
        provider: "vosk",
        kind: "stt",
        language: "pt-BR",
        description: "Modelo compacto e rápido em português, recomendado para Raspberry Pi 5 e baixa latência.",
        size_label: "31 MB",
        primary_url: "https://alphacephei.com/vosk/models/vosk-model-small-pt-0.3.zip",
        config_url: None,
    },
    CatalogEntry {
        id: "vosk-model-pt-fb-v0.1.1-20220516_2113",
        name: "Vosk Português Completo (FB v0.1.1)",
        provider: "vosk",
        kind: "stt",
        language: "pt-BR",
        description: "Modelo grande em português com maior vocabulário e precisão (requer mais RAM).",
        size_label: "1.6 GB",
        primary_url: "https://alphacephei.com/vosk/models/vosk-model-pt-fb-v0.1.1-20220516_2113.zip",
        config_url: None,
    },
    CatalogEntry {
        id: "vosk-model-small-en-us-0.15",
        name: "Vosk English US Small (0.15)",
        provider: "vosk",
        kind: "stt",
        language: "en-US",
        description: "Modelo compacto em inglês americano para comandos em inglês.",
        size_label: "40 MB",
        primary_url: "https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip",
        config_url: None,
    },
    CatalogEntry {
        id: "vosk-model-small-es-0.42",
        name: "Vosk Español Small (0.42)",
        provider: "vosk",
        kind: "stt",
        language: "es-ES",
        description: "Modelo compacto em espanhol para reconhecimento offline.",
        size_label: "39 MB",
        primary_url: "https://alphacephei.com/vosk/models/vosk-model-small-es-0.42.zip",
        config_url: None,
    },
    // --- Whisper STT (Offline Multilingual GGML via whisper.cpp) ---
    CatalogEntry {
        id: "ggml-tiny.bin",
        name: "Whisper Tiny Multilingual",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Modelo Whisper multilíngue ultrarrápido (F16). Ideal para testes rápidos em CPU.",
        size_label: "75 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
        config_url: None,
    },
    CatalogEntry {
        id: "ggml-tiny-q5_1.bin",
        name: "Whisper Tiny Multilingual Q5_1",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Versão quantizada Q5_1 do Whisper Tiny com menor uso de RAM e boa velocidade.",
        size_label: "31 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny-q5_1.bin",
        config_url: None,
    },
    CatalogEntry {
        id: "ggml-base.bin",
        name: "Whisper Base Multilingual",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Modelo Whisper Base multilíngue (F16) com ótimo equilíbrio entre português e termos em inglês.",
        size_label: "142 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        config_url: None,
    },
    CatalogEntry {
        id: "ggml-base-q5_1.bin",
        name: "Whisper Base Multilingual Q5_1 (Recomendado)",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Modelo inicial recomendado para Raspberry Pi 5: multilíngue PT+EN quantizado com ótima precisão e baixa latência.",
        size_label: "57 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
        config_url: None,
    },
    CatalogEntry {
        id: "ggml-small.bin",
        name: "Whisper Small Multilingual",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Modelo Whisper Small multilíngue (F16) de alta precisão para nomes de artistas e bandas estrangeiras.",
        size_label: "466 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        config_url: None,
    },
    CatalogEntry {
        id: "ggml-small-q5_1.bin",
        name: "Whisper Small Multilingual Q5_1",
        provider: "whisper",
        kind: "stt",
        language: "multilingual",
        description: "Versão quantizada Q5_1 do Whisper Small: alta precisão multilíngue com menos da metade da RAM.",
        size_label: "182 MB",
        primary_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
        config_url: None,
    },
    // --- Piper TTS (Offline Neural ONNX) ---
    CatalogEntry {
        id: "pt_BR-faber-medium",
        name: "Piper PT-BR — Faber (Medium)",
        provider: "piper",
        kind: "tts",
        language: "pt-BR",
        description: "Voz masculina natural em português do Brasil (qualidade média recomendada).",
        size_label: "63 MB",
        primary_url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/faber/medium/pt_BR-faber-medium.onnx",
        config_url: Some(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/faber/medium/pt_BR-faber-medium.onnx.json",
        ),
    },
    CatalogEntry {
        id: "pt_BR-cadu-medium",
        name: "Piper PT-BR — Cadu (Medium)",
        provider: "piper",
        kind: "tts",
        language: "pt-BR",
        description: "Voz masculina Cadu em português do Brasil com boa clareza em canais de voz.",
        size_label: "63 MB",
        primary_url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/cadu/medium/pt_BR-cadu-medium.onnx",
        config_url: Some(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/cadu/medium/pt_BR-cadu-medium.onnx.json",
        ),
    },
    CatalogEntry {
        id: "pt_BR-edresson-low",
        name: "Piper PT-BR — Edresson (Low)",
        provider: "piper",
        kind: "tts",
        language: "pt-BR",
        description: "Voz masculina leve em português do Brasil, otimizada para menor uso de CPU.",
        size_label: "63 MB",
        primary_url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/edresson/low/pt_BR-edresson-low.onnx",
        config_url: Some(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/edresson/low/pt_BR-edresson-low.onnx.json",
        ),
    },
    CatalogEntry {
        id: "pt_BR-jeff-medium",
        name: "Piper PT-BR — Jeff (Medium)",
        provider: "piper",
        kind: "tts",
        language: "pt-BR",
        description: "Voz masculina Jeff em português do Brasil.",
        size_label: "63 MB",
        primary_url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/jeff/medium/pt_BR-jeff-medium.onnx",
        config_url: Some(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/pt/pt_BR/jeff/medium/pt_BR-jeff-medium.onnx.json",
        ),
    },
    CatalogEntry {
        id: "en_US-lessac-medium",
        name: "Piper EN-US — Lessac (Medium)",
        provider: "piper",
        kind: "tts",
        language: "en-US",
        description: "Voz feminina natural em inglês americano.",
        size_label: "63 MB",
        primary_url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx",
        config_url: Some(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json",
        ),
    },
];

const ESPEAK_VOICES: &[(&str, &str, &str)] = &[
    ("pt-br", "eSpeak NG — Português (Brasil)", "pt-BR"),
    ("pt", "eSpeak NG — Português (Portugal)", "pt-PT"),
    ("en", "eSpeak NG — English", "en-US"),
    ("es", "eSpeak NG — Español", "es-ES"),
];

fn active_downloads() -> &'static Mutex<HashMap<String, VoiceModelDownloadProgress>> {
    static DOWNLOADS: OnceLock<Mutex<HashMap<String, VoiceModelDownloadProgress>>> =
        OnceLock::new();
    DOWNLOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn download_cancellations() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static CANCELS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    CANCELS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_download_cancel(provider: &str, id: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let mut map = download_cancellations()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.insert(download_key(provider, id), Arc::clone(&flag));
    flag
}

fn remove_download_cancel(provider: &str, id: &str) {
    let mut map = download_cancellations()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(&download_key(provider, id));
}

fn is_download_cancelled(provider: &str, id: &str) -> bool {
    let map = download_cancellations()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.get(&download_key(provider, id))
        .is_some_and(|f| f.load(Ordering::Acquire))
}

/// Cancels an active model download, removes its partial temp file, and notifies clients.
pub fn cancel_model_download(state: &AppState, provider: &str, id: &str) -> bool {
    let key = download_key(provider, id);
    let cancelled = {
        let map = download_cancellations()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(flag) = map.get(&key) {
            flag.store(true, Ordering::Release);
            true
        } else {
            false
        }
    };
    if cancelled {
        clear_download_progress(provider, id);
        state.broadcast(
            "voice_triggers.models.updated",
            serde_json::json!({ "provider": provider, "id": id, "cancelled": true }),
        );
    }
    cancelled
}

#[must_use]
pub fn whisper_models_dir(data_root: &Path) -> PathBuf {
    std::env::var("WHISPER_MODELS_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map_or_else(|| models_root_dir(data_root).join("whisper"), PathBuf::from)
}

fn download_key(provider: &str, id: &str) -> String {
    format!("{provider}:{id}")
}

fn set_download_progress(state: &AppState, progress: &VoiceModelDownloadProgress) {
    let key = download_key(&progress.provider, &progress.id);
    {
        let mut map = active_downloads()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.insert(key, progress.clone());
    }
    if let Ok(val) = serde_json::to_value(progress) {
        state.broadcast("voice_triggers.models.progress", val);
    }
}

fn clear_download_progress(provider: &str, id: &str) {
    let key = download_key(provider, id);
    let mut map = active_downloads()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.remove(&key);
}

#[must_use]
pub fn models_root_dir(data_root: &Path) -> PathBuf {
    data_root.join("models")
}

#[must_use]
pub fn piper_models_dir(data_root: &Path) -> PathBuf {
    std::env::var("PIPER_MODELS_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map_or_else(|| models_root_dir(data_root).join("piper"), PathBuf::from)
}

fn is_valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && !id.contains("..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn sanitize_model_id(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    cleaned
        .trim_matches(|c| c == '.' || c == '-')
        .chars()
        .take(100)
        .collect()
}

/// Validates that an external model URL uses HTTPS and points to an allowed host
/// (`piperhub.org`, `huggingface.co`, or `alphacephei.com`) to prevent SSRF.
pub fn validate_external_model_url(url: &str) -> AppResult<String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err(AppError::bad_request(
            "A URL do modelo deve começar com https://",
        ));
    }
    let after_scheme = &trimmed["https://".len()..];
    let host = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.contains('@') || host.contains(':') || !ALLOWED_MODEL_HOSTS.contains(&host.as_str()) {
        return Err(AppError::bad_request(
            "Host não permitido. Use URLs do PiperHub (piperhub.org), HuggingFace (huggingface.co) ou Vosk (alphacephei.com).",
        ));
    }
    Ok(trimmed.to_owned())
}

fn has_onnx_ext(path_or_url: &str) -> bool {
    let without_query = path_or_url.split(['?', '#']).next().unwrap_or(path_or_url);
    Path::new(without_query)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
}

/// Extracts `HuggingFace` `.onnx` and `.onnx.json` / `config.json` download URLs from a
/// `PiperHub` HTML page.
#[must_use]
pub fn extract_piperhub_links(html: &str) -> (Option<String>, Option<String>) {
    let mut onnx_url: Option<String> = None;
    let mut config_url: Option<String> = None;
    let mut cursor = html;

    while let Some(pos) = cursor.find("https://huggingface.co/") {
        let rest = &cursor[pos..];
        let end = rest
            .find(['"', '\'', '<', '>', '\\', ' ', '\n', '\r', '\t'])
            .unwrap_or(rest.len());
        let candidate = &rest[..end];
        if has_onnx_ext(candidate) && onnx_url.is_none() {
            onnx_url = Some(candidate.replace("/blob/", "/resolve/"));
        } else if (candidate.ends_with(".onnx.json") || candidate.ends_with("/config.json"))
            && config_url.is_none()
        {
            config_url = Some(candidate.replace("/blob/", "/resolve/"));
        }
        cursor = &rest[end..];
    }

    (onnx_url, config_url)
}

/// Normalizes a `HuggingFace` file URL (`/blob/` -> `/resolve/`) and derives a default model ID.
#[must_use]
pub fn derive_model_id_from_url(url: &str) -> Option<String> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let segment = without_query.trim_end_matches('/').rsplit('/').next()?;
    let stem = segment
        .strip_suffix(".onnx")
        .or_else(|| segment.strip_suffix(".zip"))
        .unwrap_or(segment);
    let sanitized = sanitize_model_id(stem);
    (!sanitized.is_empty()).then_some(sanitized)
}

/// Lists curated offline voice models plus locally discovered Vosk/Piper models and any
/// currently active downloads (including external `PiperHub` / `HuggingFace` models).
/// Lists curated offline voice models plus locally discovered Vosk/Whisper/Piper models,
/// annotated with active-settings and in-memory loaded status.
#[must_use]
pub fn list_voice_models_with_runtime(
    data_root: &Path,
    settings: &VoiceSettings,
    whisper: &dyn WhisperRuntime,
) -> Vec<VoiceModelInfo> {
    let mut models = list_voice_models(data_root);
    for model in &mut models {
        let is_active = (model.provider == "vosk"
            && (model.id == settings.wake_word_model
                || (settings.stt_provider == "vosk" && model.id == settings.stt_model)))
            || (model.provider == "whisper"
                && settings.stt_provider == "whisper"
                && model.id == settings.stt_model)
            || (model.provider == settings.wake_word_provider
                && model.id == settings.wake_word_model)
            || (model.provider == settings.tts_provider
                && (model.id == settings.tts_model || model.id == settings.tts_voice));
        let is_loaded = model.provider == "whisper" && whisper.is_model_loaded(&model.id);
        model.active = is_active;
        model.loaded = is_loaded;
        if is_active || is_loaded {
            model.removable = false;
        }
    }
    models
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn list_voice_models(data_root: &Path) -> Vec<VoiceModelInfo> {
    let vosk_root = models_root_dir(data_root);
    let whisper_root = whisper_models_dir(data_root);
    let piper_root = piper_models_dir(data_root);
    let has_espeak = is_espeak_available();
    let downloads_snapshot: HashMap<String, VoiceModelDownloadProgress> = active_downloads()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut models = Vec::new();

    // 1. Curated catalog entries with live installed status from disk.
    for entry in MODEL_CATALOG {
        let installed = match entry.provider {
            "vosk" => vosk_root.join(entry.id).is_dir(),
            "whisper" => is_valid_ggml_file(&whisper_root.join(entry.id)),
            "piper" => piper_root.join(format!("{}.onnx", entry.id)).is_file(),
            _ => false,
        };
        let dl = downloads_snapshot
            .get(&download_key(entry.provider, entry.id))
            .cloned();
        seen.insert((entry.provider.to_owned(), entry.id.to_owned()));
        models.push(VoiceModelInfo {
            validation_error: None,
            id: entry.id.to_owned(),
            name: entry.name.to_owned(),
            provider: entry.provider.to_owned(),
            kind: entry.kind.to_owned(),
            language: entry.language.to_owned(),
            description: entry.description.to_owned(),
            size_label: entry.size_label.to_owned(),
            installed,
            removable: installed,
            active: false,
            loaded: false,
            download: dl,
        });
    }

    // 2. Discover any extra Vosk model folders manually placed or installed externally.
    if let Ok(entries) = std::fs::read_dir(&vosk_root) {
        let mut extra_vosk: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_dir() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name == "piper" || name == "whisper" || name.starts_with('.') {
                    return None;
                }
                let looks_vosk = name.starts_with("vosk-")
                    || path.join("am").is_dir()
                    || path.join("conf").is_dir()
                    || (path.join("final.mdl").is_file() && path.join("mfcc.conf").is_file());
                looks_vosk.then_some(name)
            })
            .collect();
        extra_vosk.sort();
        for id in extra_vosk {
            if seen.insert(("vosk".to_owned(), id.clone())) {
                let dl = downloads_snapshot.get(&download_key("vosk", &id)).cloned();
                models.push(VoiceModelInfo {
                    validation_error: None,
                    name: format!("Vosk Local ({id})"),
                    id,
                    provider: "vosk".to_owned(),
                    kind: "stt".to_owned(),
                    language: "custom".to_owned(),
                    description: "Modelo Vosk instalado localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                    active: false,
                    loaded: false,
                    download: dl,
                });
            }
        }
    }

    // 2b. Discover any extra Whisper `.bin` models manually placed in `<data_root>/models/whisper/`.
    if let Ok(entries) = std::fs::read_dir(&whisper_root) {
        let mut extra_whisper: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !is_valid_ggml_file(&path) {
                    return None;
                }
                let ext = path.extension()?.to_str()?;
                if !ext.eq_ignore_ascii_case("bin") {
                    return None;
                }
                Some(e.file_name().to_string_lossy().into_owned())
            })
            .collect();
        extra_whisper.sort();
        for id in extra_whisper {
            if seen.insert(("whisper".to_owned(), id.clone())) {
                let dl = downloads_snapshot
                    .get(&download_key("whisper", &id))
                    .cloned();
                models.push(VoiceModelInfo {
                    validation_error: None,
                    name: format!("Whisper Local ({id})"),
                    id,
                    provider: "whisper".to_owned(),
                    kind: "stt".to_owned(),
                    language: "multilingual".to_owned(),
                    description: "Modelo Whisper GGML detectado localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                    active: false,
                    loaded: false,
                    download: dl,
                });
            }
        }
    }

    // 3. Discover any extra Piper `.onnx` models manually placed or installed externally.
    if let Ok(entries) = std::fs::read_dir(&piper_root) {
        let mut extra_piper: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if !path.is_file() {
                    return None;
                }
                let ext = path.extension()?.to_str()?;
                if !ext.eq_ignore_ascii_case("onnx") {
                    return None;
                }
                let stem = path.file_stem()?.to_string_lossy().into_owned();
                Some(stem)
            })
            .collect();
        extra_piper.sort();
        for id in extra_piper {
            if seen.insert(("piper".to_owned(), id.clone())) {
                let dl = downloads_snapshot.get(&download_key("piper", &id)).cloned();
                models.push(VoiceModelInfo {
                    validation_error: None,
                    name: format!("Piper ({id})"),
                    id,
                    provider: "piper".to_owned(),
                    kind: "tts".to_owned(),
                    language: "custom".to_owned(),
                    description: "Voz Piper .onnx instalada localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                    active: false,
                    loaded: false,
                    download: dl,
                });
            }
        }
    }

    // Native acoustic templates are executable models, not invisible import metadata.
    if let Ok(entries) = std::fs::read_dir(models_root_dir(data_root).join("kws")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("wav"))
            {
                continue;
            }
            let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let validation_error = (|| -> AppResult<()> {
                let root = models_root_dir(data_root).join("kws");
                let safe = assert_scoped_path(&root, &path)?;
                if std::fs::metadata(&safe)?.len() > MAX_KWS_MODEL_BYTES as u64 {
                    return Err(AppError::bad_request("Amostra excede 10 MiB"));
                }
                let bytes = std::fs::read(safe)?;
                let (pcm, _) =
                    crate::domain::voice::engine::parse_wav_to_canonical_16k_mono(&bytes)
                        .map_err(AppError::from)?;
                if crate::domain::voice::kws_native::extract_mfcc_frames(&pcm).len() < 8 {
                    return Err(AppError::bad_request("Amostra sem fala suficiente"));
                }
                Ok(())
            })()
            .err()
            .map(|error| error.to_string());
            models.push(VoiceModelInfo {
                validation_error,
                id: id.to_owned(),
                name: format!("KWS ({id})"),
                provider: "native_kws".to_owned(),
                kind: "kws".to_owned(),
                language: "pt-BR".to_owned(),
                description: "Template acústico MFCC/DTW local".to_owned(),
                size_label: "Local".to_owned(),
                installed: true,
                removable: true,
                active: false,
                loaded: false,
                download: None,
            });
        }
    }

    // 4. Include in-progress external downloads that are not yet in catalog or on disk.
    for progress in downloads_snapshot.values() {
        if seen.insert((progress.provider.clone(), progress.id.clone())) {
            models.insert(
                0,
                VoiceModelInfo {
                    validation_error: None,
                    id: progress.id.clone(),
                    name: progress.name.clone(),
                    provider: progress.provider.clone(),
                    kind: progress.kind.clone(),
                    language: "externo".to_owned(),
                    description: "Modelo externo sendo baixado para o servidor.".to_owned(),
                    size_label: progress.total_bytes.map_or_else(
                        || "Externo".to_owned(),
                        |b| {
                            #[allow(clippy::cast_precision_loss)]
                            let mb = b as f64 / (1024.0 * 1024.0);
                            format!("{mb:.1} MB")
                        },
                    ),
                    installed: false,
                    removable: false,
                    active: false,
                    loaded: false,
                    download: Some(progress.clone()),
                },
            );
        }
    }

    // 5. Built-in eSpeak NG voices.
    for &(id, name, language) in ESPEAK_VOICES {
        models.push(VoiceModelInfo {
            validation_error: None,
            id: id.to_owned(),
            name: name.to_owned(),
            provider: "espeak-ng".to_owned(),
            kind: "tts".to_owned(),
            language: language.to_owned(),
            description: "Voz integrada ultra leve do eSpeak NG (não requer download adicional)."
                .to_owned(),
            size_label: "Integrado".to_owned(),
            installed: has_espeak,
            removable: false,
            active: false,
            loaded: false,
            download: None,
        });
    }

    models
}

mod installation;
pub use installation::{
    remove_installed_model, remove_installed_model_checked, start_catalog_model_install,
    start_external_model_install,
};
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_catalog_and_detects_installed_vosk_and_piper_models() {
        let dir = tempfile::tempdir().expect("tempdir");
        let vosk_dir = dir.path().join("models").join("vosk-model-small-pt-0.3");
        let piper_dir = dir.path().join("models").join("piper");
        std::fs::create_dir_all(&vosk_dir).expect("mkdir vosk");
        std::fs::create_dir_all(&piper_dir).expect("mkdir piper");
        std::fs::write(piper_dir.join("pt_BR-faber-medium.onnx"), b"onnx").expect("write onnx");
        std::fs::write(piper_dir.join("pt_BR-custom-test.onnx"), b"onnx").expect("write custom");

        let list = list_voice_models(dir.path());
        let vosk = list
            .iter()
            .find(|m| m.provider == "vosk" && m.id == "vosk-model-small-pt-0.3")
            .expect("vosk catalog entry");
        assert!(vosk.installed);
        assert!(vosk.removable);

        let faber = list
            .iter()
            .find(|m| m.provider == "piper" && m.id == "pt_BR-faber-medium")
            .expect("faber entry");
        assert!(faber.installed);

        let custom = list
            .iter()
            .find(|m| m.provider == "piper" && m.id == "pt_BR-custom-test")
            .expect("custom piper entry");
        assert!(custom.installed);

        remove_installed_model(dir.path(), "piper", "pt_BR-custom-test").expect("remove");
        assert!(!piper_dir.join("pt_BR-custom-test.onnx").exists());
        assert!(remove_installed_model(dir.path(), "piper", "../escape").is_err());
    }

    #[test]
    fn extracts_piperhub_links_and_validates_allowed_hosts() {
        let sample_html = r#"
            <a href="https://huggingface.co/Lucasllfs/Razo-piper-voice/resolve/main/pt-BR-razo-medium.onnx">onnx</a>
            <a href="https://huggingface.co/Lucasllfs/Razo-piper-voice/resolve/main/config.json">cfg</a>
        "#;
        let (onnx, cfg) = extract_piperhub_links(sample_html);
        assert_eq!(
            onnx.as_deref(),
            Some(
                "https://huggingface.co/Lucasllfs/Razo-piper-voice/resolve/main/pt-BR-razo-medium.onnx"
            )
        );
        assert_eq!(
            cfg.as_deref(),
            Some("https://huggingface.co/Lucasllfs/Razo-piper-voice/resolve/main/config.json")
        );
        assert_eq!(
            derive_model_id_from_url(onnx.as_deref().unwrap_or("")).as_deref(),
            Some("pt-BR-razo-medium")
        );

        assert!(
            validate_external_model_url(
                "https://piperhub.org/pt/model/razo-brazilian-portuguese-voice"
            )
            .is_ok()
        );
        assert!(
            validate_external_model_url("https://huggingface.co/Lucasllfs/Razo-piper-voice")
                .is_ok()
        );
        assert!(validate_external_model_url("http://127.0.0.1/model.onnx").is_err());
        assert!(validate_external_model_url("https://evil.example.com/model.onnx").is_err());
    }
}
