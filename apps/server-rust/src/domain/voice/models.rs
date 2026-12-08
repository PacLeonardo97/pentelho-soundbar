use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::voice::bootstrap::{extract_zip_to_dir, is_espeak_available};
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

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

/// Lists curated offline voice models plus any locally discovered Vosk directories
/// and Piper `.onnx` models on disk.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn list_voice_models(data_root: &Path) -> Vec<VoiceModelInfo> {
    let vosk_root = models_root_dir(data_root);
    let piper_root = piper_models_dir(data_root);
    let has_espeak = is_espeak_available();

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut models = Vec::new();

    // 1. Curated catalog entries with live installed status from disk.
    for entry in MODEL_CATALOG {
        let installed = match entry.provider {
            "vosk" => vosk_root.join(entry.id).is_dir(),
            "piper" => piper_root.join(format!("{}.onnx", entry.id)).is_file(),
            _ => false,
        };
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
        });
    }

    // 2. Discover any extra Vosk model folders manually placed in `<data_root>/models/`.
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
                // Treat directory as a Vosk model if it has typical Vosk subdirs or starts with "vosk-".
                let looks_vosk = name.starts_with("vosk-")
                    || path.join("am").is_dir()
                    || path.join("conf").is_dir();
                looks_vosk.then_some(name)
            })
            .collect();
        extra_vosk.sort();
        for id in extra_vosk {
            if seen.insert(("vosk".to_owned(), id.clone())) {
                models.push(VoiceModelInfo {
                    name: format!("Vosk Local ({id})"),
                    id,
                    provider: "vosk".to_owned(),
                    kind: "stt".to_owned(),
                    language: "custom".to_owned(),
                    description: "Modelo Vosk detectado localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                });
            }
        }
    }

    // 3. Discover any extra Piper `.onnx` models manually placed in `<data_root>/models/piper/`.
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
                models.push(VoiceModelInfo {
                    name: format!("Piper Local ({id})"),
                    id,
                    provider: "piper".to_owned(),
                    kind: "tts".to_owned(),
                    language: "custom".to_owned(),
                    description: "Modelo Piper .onnx detectado localmente em disco.".to_owned(),
                    size_label: "Local".to_owned(),
                    installed: true,
                    removable: true,
                });
            }
        }
    }

    // 4. Built-in eSpeak NG voices (installed when system `espeak-ng` is available).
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
        });
    }

    models
}

/// Downloads and installs a catalog model into `<data_root>/models` (Vosk) or
/// `<data_root>/models/piper` (Piper `.onnx` + `.onnx.json`).
pub async fn install_catalog_model(data_root: &Path, model_id: &str) -> AppResult<VoiceModelInfo> {
    let trimmed = model_id.trim();
    let entry = MODEL_CATALOG
        .iter()
        .find(|e| e.id == trimmed)
        .ok_or_else(|| {
            AppError::not_found(format!("Modelo '{trimmed}' não encontrado no catálogo"))
        })?;

    match entry.provider {
        "vosk" => install_vosk_model(data_root, entry).await?,
        "piper" => install_piper_model(data_root, entry).await?,
        other => {
            return Err(AppError::bad_request(format!(
                "Provider '{other}' não suporta instalação por download"
            )));
        }
    }

    list_voice_models(data_root)
        .into_iter()
        .find(|m| m.provider == entry.provider && m.id == entry.id)
        .ok_or_else(|| AppError::internal("Modelo instalado mas não encontrado após extração"))
}

/// Removes an installed Vosk or Piper model from disk.
pub fn remove_installed_model(data_root: &Path, provider: &str, model_id: &str) -> AppResult<()> {
    let id = model_id.trim();
    if !is_valid_model_id(id) {
        return Err(AppError::bad_request("Identificador de modelo inválido"));
    }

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

async fn download_to_file(url: &str, dest: &Path) -> AppResult<()> {
    let url = url.to_owned();
    let dest = dest.to_path_buf();
    tokio::task::spawn_blocking(move || {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension("download.tmp");
        let out = Command::new("curl")
            .args([
                "-fsSL",
                "--connect-timeout",
                "15",
                "--max-time",
                "600",
                "-o",
                &tmp.to_string_lossy(),
                &url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                AppError::service_unavailable(format!("Falha ao executar curl: {err}"))
            })?;

        if !out.status.success() {
            let _ = std::fs::remove_file(&tmp);
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Falha ao baixar modelo: {}",
                stderr.trim()
            )));
        }
        std::fs::rename(&tmp, dest)?;
        Ok(())
    })
    .await
    .map_err(|err| AppError::internal(format!("Falha na task de download de modelo: {err}")))?
}

async fn install_vosk_model(data_root: &Path, entry: &CatalogEntry) -> AppResult<()> {
    let root = models_root_dir(data_root);
    std::fs::create_dir_all(&root)?;
    let target_dir = root.join(entry.id);
    assert_scoped_path(&root, &target_dir)?;
    if target_dir.is_dir() {
        return Ok(());
    }

    let zip_path = root.join(format!("{}.zip", entry.id));
    download_to_file(entry.primary_url, &zip_path).await?;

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

async fn install_piper_model(data_root: &Path, entry: &CatalogEntry) -> AppResult<()> {
    let root = piper_models_dir(data_root);
    std::fs::create_dir_all(&root)?;
    let onnx_path = root.join(format!("{}.onnx", entry.id));
    assert_scoped_path(&root, &onnx_path)?;

    download_to_file(entry.primary_url, &onnx_path).await?;
    if let Some(cfg_url) = entry.config_url {
        let json_path = root.join(format!("{}.onnx.json", entry.id));
        assert_scoped_path(&root, &json_path)?;
        if let Err(err) = download_to_file(cfg_url, &json_path).await {
            let _ = std::fs::remove_file(&onnx_path);
            return Err(err);
        }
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

        // Removing custom piper model succeeds and marks it absent.
        remove_installed_model(dir.path(), "piper", "pt_BR-custom-test").expect("remove");
        assert!(!piper_dir.join("pt_BR-custom-test.onnx").exists());

        // Path traversal is rejected.
        assert!(remove_installed_model(dir.path(), "piper", "../escape").is_err());
    }
}
