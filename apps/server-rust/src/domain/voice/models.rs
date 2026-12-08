use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::voice::bootstrap::{extract_zip_to_dir, is_espeak_available};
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

/// Metadata for a local offline STT (Vosk) or TTS (Piper / eSpeak NG) voice model.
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<VoiceModelDownloadProgress>,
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
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn list_voice_models(data_root: &Path) -> Vec<VoiceModelInfo> {
    let vosk_root = models_root_dir(data_root);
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
            "piper" => piper_root.join(format!("{}.onnx", entry.id)).is_file(),
            _ => false,
        };
        let dl = downloads_snapshot
            .get(&download_key(entry.provider, entry.id))
            .cloned();
        seen.insert((entry.provider.to_owned(), entry.id.to_owned()));
        models.push(VoiceModelInfo {
            id: entry.id.to_owned(),
            name: entry.name.to_owned(),
            provider: entry.provider.to_owned(),
            kind: entry.kind.to_owned(),
            language: entry.language.to_owned(),
            description: entry.description.to_owned(),
            size_label: entry.size_label.to_owned(),
            installed,
            removable: installed,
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
                if name == "piper" || name.starts_with('.') {
                    return None;
                }
                let looks_vosk = name.starts_with("vosk-")
                    || path.join("am").is_dir()
                    || path.join("conf").is_dir();
                looks_vosk.then_some(name)
            })
            .collect();
        extra_vosk.sort();
        for id in extra_vosk {
            if seen.insert(("vosk".to_owned(), id.clone())) {
                let dl = downloads_snapshot.get(&download_key("vosk", &id)).cloned();
                models.push(VoiceModelInfo {
                    name: format!("Vosk Local ({id})"),
                    id,
                    provider: "vosk".to_owned(),
                    kind: "stt".to_owned(),
                    language: "custom".to_owned(),
                    description: "Modelo Vosk instalado localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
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
                    name: format!("Piper ({id})"),
                    id,
                    provider: "piper".to_owned(),
                    kind: "tts".to_owned(),
                    language: "custom".to_owned(),
                    description: "Voz Piper .onnx instalada localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                    download: dl,
                });
            }
        }
    }

    // 4. Include in-progress external downloads that are not yet in catalog or on disk.
    for progress in downloads_snapshot.values() {
        if seen.insert((progress.provider.clone(), progress.id.clone())) {
            models.insert(
                0,
                VoiceModelInfo {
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
                    download: Some(progress.clone()),
                },
            );
        }
    }

    // 5. Built-in eSpeak NG voices.
    for &(id, name, language) in ESPEAK_VOICES {
        models.push(VoiceModelInfo {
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
            download: None,
        });
    }

    models
}

/// Starts a background download for a curated catalog model and returns immediately with
/// the initial progress state so the UI can display live download progress.
pub fn start_catalog_model_install(
    state: AppState,
    model_id: &str,
) -> AppResult<VoiceModelDownloadProgress> {
    let trimmed = model_id.trim();
    let entry = MODEL_CATALOG
        .iter()
        .find(|e| e.id == trimmed)
        .ok_or_else(|| {
            AppError::not_found(format!("Modelo '{trimmed}' não encontrado no catálogo"))
        })?;

    let initial = VoiceModelDownloadProgress {
        id: entry.id.to_owned(),
        name: entry.name.to_owned(),
        provider: entry.provider.to_owned(),
        kind: entry.kind.to_owned(),
        status: "downloading".to_owned(),
        percent: 0,
        downloaded_bytes: 0,
        total_bytes: None,
        stage: "Iniciando download…".to_owned(),
        error: None,
    };
    set_download_progress(&state, &initial);

    let data_root = state.env.storage.data_root.clone();
    let provider = entry.provider.to_owned();
    let id = entry.id.to_owned();
    let name = entry.name.to_owned();
    let kind = entry.kind.to_owned();
    let primary_url = entry.primary_url.to_owned();
    let config_url = entry.config_url.map(str::to_owned);

    tokio::spawn(async move {
        let res = match provider.as_str() {
            "vosk" => install_vosk_from_url(&state, &data_root, &id, &name, &primary_url).await,
            "piper" => {
                install_piper_from_urls(
                    &state,
                    &data_root,
                    &id,
                    &name,
                    &primary_url,
                    config_url.as_deref(),
                )
                .await
            }
            _ => Err(AppError::bad_request(
                "Provider não suportado para download",
            )),
        };

        finish_download_task(&state, &provider, &kind, &id, &name, res);
    });

    Ok(initial)
}

/// Validates and starts a background download for an external model from `PiperHub`,
/// `HuggingFace`, or a Vosk `.zip` URL. Returns immediately so the modal can close and
/// `/voice-models` can show live progress.
pub fn start_external_model_install(
    state: AppState,
    req: &InstallExternalVoiceModelRequest,
) -> AppResult<VoiceModelDownloadProgress> {
    let provider = req.provider.trim().to_ascii_lowercase();
    if provider != "piper" && provider != "vosk" {
        return Err(AppError::bad_request("Provider deve ser 'piper' ou 'vosk'"));
    }
    let url = validate_external_model_url(&req.url)?;
    let config_url = match req.config_url.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Some(validate_external_model_url(s)?),
        _ => None,
    };

    let model_id = match req.model_id.as_deref().map(sanitize_model_id) {
        Some(custom) if !custom.is_empty() => custom,
        _ => derive_model_id_from_url(&url).ok_or_else(|| {
            AppError::bad_request(
                "Não foi possível inferir o identificador do modelo pela URL; informe o campo ID.",
            )
        })?,
    };
    if !is_valid_model_id(&model_id) {
        return Err(AppError::bad_request("Identificador do modelo inválido"));
    }

    let kind = if provider == "vosk" { "stt" } else { "tts" }.to_owned();
    let display_name = if provider == "vosk" {
        format!("Vosk ({model_id})")
    } else {
        format!("Piper ({model_id})")
    };

    let initial = VoiceModelDownloadProgress {
        id: model_id.clone(),
        name: display_name.clone(),
        provider: provider.clone(),
        kind: kind.clone(),
        status: "resolving".to_owned(),
        percent: 0,
        downloaded_bytes: 0,
        total_bytes: None,
        stage: "Resolvendo arquivos do modelo…".to_owned(),
        error: None,
    };
    set_download_progress(&state, &initial);

    let data_root = state.env.storage.data_root.clone();
    tokio::spawn(async move {
        let res = if provider == "vosk" {
            install_vosk_from_url(&state, &data_root, &model_id, &display_name, &url).await
        } else {
            resolve_and_install_external_piper(
                &state,
                &data_root,
                &model_id,
                &display_name,
                &url,
                config_url.as_deref(),
            )
            .await
        };

        finish_download_task(&state, &provider, &kind, &model_id, &display_name, res);
    });

    Ok(initial)
}

fn finish_download_task(
    state: &AppState,
    provider: &str,
    kind: &str,
    id: &str,
    name: &str,
    result: AppResult<()>,
) {
    match result {
        Ok(()) => {
            let done = VoiceModelDownloadProgress {
                id: id.to_owned(),
                name: name.to_owned(),
                provider: provider.to_owned(),
                kind: kind.to_owned(),
                status: "completed".to_owned(),
                percent: 100,
                downloaded_bytes: 0,
                total_bytes: None,
                stage: "Instalação concluída".to_owned(),
                error: None,
            };
            if let Ok(val) = serde_json::to_value(&done) {
                state.broadcast("voice_triggers.models.progress", val);
            }
            clear_download_progress(provider, id);
            state.broadcast(
                "voice_triggers.models.updated",
                serde_json::json!({ "provider": provider, "id": id }),
            );
        }
        Err(err) => {
            tracing::warn!(provider, id, error = %err, "voice model download failed");
            let failed = VoiceModelDownloadProgress {
                id: id.to_owned(),
                name: name.to_owned(),
                provider: provider.to_owned(),
                kind: kind.to_owned(),
                status: "error".to_owned(),
                percent: 0,
                downloaded_bytes: 0,
                total_bytes: None,
                stage: "Falha no download".to_owned(),
                error: Some(err.to_string()),
            };
            set_download_progress(state, &failed);
        }
    }
}

/// Removes an installed Vosk or Piper model from disk.
pub fn remove_installed_model(data_root: &Path, provider: &str, model_id: &str) -> AppResult<()> {
    let id = model_id.trim();
    if !is_valid_model_id(id) {
        return Err(AppError::bad_request("Identificador de modelo inválido"));
    }
    clear_download_progress(provider, id);

    match provider {
        "vosk" => {
            let root = models_root_dir(data_root);
            let target = root.join(id);
            assert_scoped_path(&root, &target)?;
            if !target.is_dir() {
                return Err(AppError::not_found("Modelo Vosk não instalado"));
            }
            std::fs::remove_dir_all(&target)?;
            Ok(())
        }
        "piper" => {
            let root = piper_models_dir(data_root);
            let onnx = root.join(format!("{id}.onnx"));
            let json = root.join(format!("{id}.onnx.json"));
            assert_scoped_path(&root, &onnx)?;
            if !onnx.is_file() {
                return Err(AppError::not_found("Modelo Piper não instalado"));
            }
            std::fs::remove_file(&onnx)?;
            if json.is_file() {
                let _ = std::fs::remove_file(&json);
            }
            Ok(())
        }
        _ => Err(AppError::bad_request(
            "Apenas modelos 'vosk' ou 'piper' podem ser removidos",
        )),
    }
}

async fn resolve_and_install_external_piper(
    state: &AppState,
    data_root: &Path,
    model_id: &str,
    display_name: &str,
    url: &str,
    explicit_config_url: Option<&str>,
) -> AppResult<()> {
    let (onnx_url, resolved_config_url) = if url.contains("://piperhub.org/")
        || url.contains("://www.piperhub.org/")
    {
        let html = fetch_text(url).await?;
        let (found_onnx, found_cfg) = extract_piperhub_links(&html);
        let onnx = found_onnx.ok_or_else(|| {
            AppError::bad_request("Não foi encontrado nenhum link .onnx nessa página do PiperHub.")
        })?;
        (
            validate_external_model_url(&onnx)?,
            explicit_config_url.map(str::to_owned).or(found_cfg),
        )
    } else if has_onnx_ext(url) {
        let normalized = url.replace("/blob/", "/resolve/");
        (normalized, explicit_config_url.map(str::to_owned))
    } else if url.contains("://huggingface.co/") || url.contains("://www.huggingface.co/") {
        let (found_onnx, found_cfg) = resolve_huggingface_repo_onnx(url).await?;
        (
            validate_external_model_url(&found_onnx)?,
            explicit_config_url.map(str::to_owned).or(found_cfg),
        )
    } else {
        return Err(AppError::bad_request(
            "Informe uma URL do PiperHub, repositório HuggingFace ou link direto .onnx.",
        ));
    };

    install_piper_from_urls(
        state,
        data_root,
        model_id,
        display_name,
        &onnx_url,
        resolved_config_url.as_deref(),
    )
    .await
}

async fn resolve_huggingface_repo_onnx(repo_url: &str) -> AppResult<(String, Option<String>)> {
    let without_query = repo_url.split(['?', '#']).next().unwrap_or(repo_url);
    let after = without_query
        .strip_prefix("https://huggingface.co/")
        .or_else(|| without_query.strip_prefix("https://www.huggingface.co/"))
        .unwrap_or("");
    let parts: Vec<&str> = after.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return Err(AppError::bad_request(
            "URL do HuggingFace inválida. Use https://huggingface.co/<usuario>/<repositorio> ou link direto .onnx.",
        ));
    }
    let repo_id = format!("{}/{}", parts[0], parts[1]);
    let api_url = format!("https://huggingface.co/api/models/{repo_id}");
    let body = fetch_text(&api_url).await?;
    let parsed: serde_json::Value = serde_json::from_str(&body).map_err(|err| {
        AppError::service_unavailable(format!("Resposta inválida da API HuggingFace: {err}"))
    })?;
    let siblings = parsed["siblings"]
        .as_array()
        .ok_or_else(|| AppError::bad_request("Repositório HuggingFace sem arquivos listados"))?;

    let mut onnx_file: Option<String> = None;
    let mut cfg_file: Option<String> = None;
    for item in siblings {
        let Some(fname) = item["rfilename"].as_str() else {
            continue;
        };
        if has_onnx_ext(fname) && onnx_file.is_none() {
            onnx_file = Some(fname.to_owned());
        } else if (fname.ends_with(".onnx.json")
            || fname == "config.json"
            || fname.ends_with("/config.json"))
            && cfg_file.is_none()
        {
            cfg_file = Some(fname.to_owned());
        }
    }

    let onnx_name = onnx_file.ok_or_else(|| {
        AppError::bad_request("Nenhum arquivo .onnx encontrado nesse repositório HuggingFace.")
    })?;
    let onnx_url = format!("https://huggingface.co/{repo_id}/resolve/main/{onnx_name}");
    let cfg_url = cfg_file.map(|c| format!("https://huggingface.co/{repo_id}/resolve/main/{c}"));
    Ok((onnx_url, cfg_url))
}

async fn fetch_text(url: &str) -> AppResult<String> {
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        let out = Command::new("curl")
            .args(["-fsSL", "--connect-timeout", "15", "--max-time", "30", &url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                AppError::service_unavailable(format!("Falha ao consultar URL: {err}"))
            })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Erro ao acessar {url}: {}",
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    })
    .await
    .map_err(|err| AppError::internal(format!("Task de resolução falhou: {err}")))?
}

async fn probe_content_length(url: &str) -> Option<u64> {
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        let out = Command::new("curl")
            .args([
                "-fsSLI",
                "--connect-timeout",
                "10",
                "--max-time",
                "20",
                &url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let headers = String::from_utf8_lossy(&out.stdout);
        // Take the last Content-Length header (after any HTTP 302 redirects).
        headers
            .lines()
            .filter_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<u64>().ok()
                } else {
                    None
                }
            })
            .next_back()
    })
    .await
    .ok()
    .flatten()
}

#[allow(clippy::too_many_arguments)]
async fn download_to_file_with_progress(
    state: &AppState,
    provider: &str,
    kind: &str,
    model_id: &str,
    model_name: &str,
    step_label: &str,
    url: &str,
    dest: &Path,
) -> AppResult<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let total_bytes = probe_content_length(url).await;
    let tmp = dest.with_extension("download.tmp");
    let _ = std::fs::remove_file(&tmp);

    set_download_progress(
        state,
        &VoiceModelDownloadProgress {
            id: model_id.to_owned(),
            name: model_name.to_owned(),
            provider: provider.to_owned(),
            kind: kind.to_owned(),
            status: "downloading".to_owned(),
            percent: 0,
            downloaded_bytes: 0,
            total_bytes,
            stage: step_label.to_owned(),
            error: None,
        },
    );

    let url_owned = url.to_owned();
    let tmp_for_curl = tmp.clone();
    let mut download_handle = tokio::task::spawn_blocking(move || {
        let out = Command::new("curl")
            .args([
                "-fsSL",
                "--connect-timeout",
                "15",
                "--max-time",
                "600",
                "-o",
                &tmp_for_curl.to_string_lossy(),
                &url_owned,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                AppError::service_unavailable(format!("Falha ao executar curl: {err}"))
            })?;

        if !out.status.success() {
            let _ = std::fs::remove_file(&tmp_for_curl);
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Falha ao baixar modelo: {}",
                stderr.trim()
            )));
        }
        Ok(())
    });

    // Poll downloaded file size every 250ms and broadcast live percentage over WebSocket.
    let mut interval = tokio::time::interval(Duration::from_millis(250));
    let curl_result = loop {
        tokio::select! {
            res = &mut download_handle => {
                break res.map_err(|err| AppError::internal(format!("Falha na task de download: {err}")))?;
            }
            _ = interval.tick() => {
                let downloaded = std::fs::metadata(&tmp).map_or(0, |m| m.len());
                #[allow(clippy::cast_possible_truncation)]
                let percent = total_bytes
                    .filter(|&t| t > 0)
                    .map_or(0, |t| ((downloaded.saturating_mul(100)) / t).min(99) as u8);
                set_download_progress(
                    state,
                    &VoiceModelDownloadProgress {
                        id: model_id.to_owned(),
                        name: model_name.to_owned(),
                        provider: provider.to_owned(),
                        kind: kind.to_owned(),
                        status: "downloading".to_owned(),
                        percent,
                        downloaded_bytes: downloaded,
                        total_bytes,
                        stage: step_label.to_owned(),
                        error: None,
                    },
                );
            }
        }
    };

    curl_result?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

async fn install_vosk_from_url(
    state: &AppState,
    data_root: &Path,
    model_id: &str,
    model_name: &str,
    url: &str,
) -> AppResult<()> {
    let root = models_root_dir(data_root);
    std::fs::create_dir_all(&root)?;
    let target_dir = root.join(model_id);
    assert_scoped_path(&root, &target_dir)?;
    if target_dir.is_dir() {
        return Ok(());
    }

    let zip_path = root.join(format!("{model_id}.zip"));
    download_to_file_with_progress(
        state,
        "vosk",
        "stt",
        model_id,
        model_name,
        "Baixando arquivo Vosk (.zip)…",
        url,
        &zip_path,
    )
    .await?;

    set_download_progress(
        state,
        &VoiceModelDownloadProgress {
            id: model_id.to_owned(),
            name: model_name.to_owned(),
            provider: "vosk".to_owned(),
            kind: "stt".to_owned(),
            status: "extracting".to_owned(),
            percent: 99,
            downloaded_bytes: 0,
            total_bytes: None,
            stage: "Extraindo modelo Vosk…".to_owned(),
            error: None,
        },
    );

    let root_for_zip = root.clone();
    let zip_for_task = zip_path.clone();
    tokio::task::spawn_blocking(move || {
        let res =
            extract_zip_to_dir(&zip_for_task, &root_for_zip).map_err(AppError::service_unavailable);
        let _ = std::fs::remove_file(&zip_for_task);
        res
    })
    .await
    .map_err(|err| AppError::internal(format!("Falha na task de extração do modelo: {err}")))?
}

async fn install_piper_from_urls(
    state: &AppState,
    data_root: &Path,
    model_id: &str,
    model_name: &str,
    onnx_url: &str,
    config_url: Option<&str>,
) -> AppResult<()> {
    let root = piper_models_dir(data_root);
    std::fs::create_dir_all(&root)?;
    let onnx_path = root.join(format!("{model_id}.onnx"));
    let json_path = root.join(format!("{model_id}.onnx.json"));
    assert_scoped_path(&root, &onnx_path)?;
    assert_scoped_path(&root, &json_path)?;

    download_to_file_with_progress(
        state,
        "piper",
        "tts",
        model_id,
        model_name,
        "Baixando modelo Piper (.onnx)…",
        onnx_url,
        &onnx_path,
    )
    .await?;

    // Download the companion Piper JSON config (explicit URL -> `<onnx_url>.json` -> `<dir>/config.json`).
    let mut candidates = Vec::new();
    if let Some(explicit) = config_url {
        candidates.push(explicit.to_owned());
    }
    candidates.push(format!("{onnx_url}.json"));
    if let Some((dir, _)) = onnx_url.rsplit_once('/') {
        candidates.push(format!("{dir}/config.json"));
    }

    let mut last_err = None;
    let mut downloaded_cfg = false;
    for candidate in candidates {
        match download_to_file_with_progress(
            state,
            "piper",
            "tts",
            model_id,
            model_name,
            "Baixando configuração (.onnx.json)…",
            &candidate,
            &json_path,
        )
        .await
        {
            Ok(()) => {
                downloaded_cfg = true;
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }

    if !downloaded_cfg {
        let _ = std::fs::remove_file(&onnx_path);
        return Err(last_err.unwrap_or_else(|| {
            AppError::service_unavailable(
                "Não foi possível baixar o arquivo de configuração (.onnx.json) do modelo Piper",
            )
        }));
    }

    Ok(())
}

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
