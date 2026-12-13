//! Background model installation, downloads and extraction.
use super::{
    AppError, AppResult, AppState, Command, Duration, InstallExternalVoiceModelRequest,
    MODEL_CATALOG, Path, Stdio, VoiceModelDownloadProgress, VoiceSettings, WhisperRuntime,
    assert_scoped_path, clear_download_progress, derive_model_id_from_url, extract_piperhub_links,
    extract_zip_to_dir, has_onnx_ext, is_download_cancelled, is_valid_ggml_file, is_valid_model_id,
    models_root_dir, piper_models_dir, register_download_cancel, remove_download_cancel,
    sanitize_model_id, set_download_progress, validate_external_model_url, whisper_models_dir,
};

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
        diagnostic: None,
    };
    let _ = register_download_cancel(entry.provider, entry.id);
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
            "whisper" => {
                install_whisper_from_url(&state, &data_root, &id, &name, &primary_url).await
            }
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
        diagnostic: None,
    };
    let _ = register_download_cancel(&provider, &model_id);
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

pub(super) fn finish_download_task(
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
                diagnostic: None,
            };
            if let Ok(val) = serde_json::to_value(&done) {
                state.broadcast("voice_triggers.models.progress", val);
            }
            clear_download_progress(provider, id);
            remove_download_cancel(provider, id);
            state.broadcast(
                "voice_triggers.models.updated",
                serde_json::json!({ "provider": provider, "id": id }),
            );
        }
        Err(err) => {
            let was_cancelled = is_download_cancelled(provider, id);
            remove_download_cancel(provider, id);
            if was_cancelled {
                clear_download_progress(provider, id);
                return;
            }
            let diagnostic = match err {
                AppError::Voice(error) => *error,
                other => crate::domain::voice::engine::VoiceError::recoverable(
                    provider,
                    other.to_string(),
                )
                .context("model_manager", Some(id), None),
            };
            tracing::warn!(target: "soundbot::voice::diagnostic", provider, code = %diagnostic.code,
                correlation_id = %diagnostic.correlation_id, "voice model download failed");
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
                error: Some(diagnostic.message.clone()),
                diagnostic: Some(diagnostic),
            };
            set_download_progress(state, &failed);
        }
    }
}

/// Removes an installed model only if it is not currently active in settings or loaded in memory.
pub fn remove_installed_model_checked(
    data_root: &Path,
    provider: &str,
    model_id: &str,
    settings: &VoiceSettings,
    whisper: &dyn WhisperRuntime,
) -> AppResult<()> {
    let id = model_id.trim();
    let in_use = (provider == "vosk"
        && (id == settings.wake_word_model
            || (settings.stt_provider == "vosk" && id == settings.stt_model)))
        || (provider == "whisper"
            && ((settings.stt_provider == "whisper" && id == settings.stt_model)
                || whisper.is_model_loaded(id)))
        || (provider == settings.wake_word_provider && id == settings.wake_word_model)
        || (provider == settings.tts_provider
            && (id == settings.tts_model || id == settings.tts_voice));
    if in_use {
        return Err(AppError::conflict(
            "Não é possível remover um modelo que está ativo nas configurações ou carregado em memória. Selecione outro modelo primeiro.",
        ));
    }
    remove_installed_model(data_root, provider, id)
}

/// Removes an installed Vosk, Whisper, or Piper model from disk.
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
        "whisper" => {
            let root = whisper_models_dir(data_root);
            let target = root.join(id);
            assert_scoped_path(&root, &target)?;
            if !target.is_file() {
                return Err(AppError::not_found("Modelo Whisper não instalado"));
            }
            std::fs::remove_file(&target)?;
            Ok(())
        }
        "native_kws" => {
            let root = models_root_dir(data_root).join("kws");
            let target = root.join(id);
            assert_scoped_path(&root, &target)?;
            if !target.is_file() {
                return Err(AppError::not_found("Template KWS não instalado"));
            }
            std::fs::remove_file(&target)?;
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
            "Provider de modelo não suporta remoção",
        )),
    }
}

pub(super) async fn install_whisper_from_url(
    state: &AppState,
    data_root: &Path,
    model_id: &str,
    model_name: &str,
    url: &str,
) -> AppResult<()> {
    let root = whisper_models_dir(data_root);
    std::fs::create_dir_all(&root)?;
    let target = root.join(model_id);
    assert_scoped_path(&root, &target)?;

    download_to_file_with_progress(
        state,
        "whisper",
        "stt",
        model_id,
        model_name,
        "Baixando modelo Whisper GGML (.bin)…",
        url,
        &target,
    )
    .await?;

    if !is_valid_ggml_file(&target) {
        let _ = std::fs::remove_file(&target);
        return Err(AppError::service_unavailable(
            "Arquivo GGML do Whisper inválido ou incompleto após o download",
        ));
    }
    Ok(())
}

pub(super) async fn resolve_and_install_external_piper(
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

pub(super) async fn resolve_huggingface_repo_onnx(
    repo_url: &str,
) -> AppResult<(String, Option<String>)> {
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

pub(super) async fn fetch_text(url: &str) -> AppResult<String> {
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

pub(super) async fn probe_content_length(url: &str) -> Option<u64> {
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

pub(super) fn run_cancellable_curl(
    url: &str,
    tmp_path: &Path,
    provider: &str,
    model_id: &str,
) -> AppResult<()> {
    let mut child = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "15",
            "--max-time",
            "600",
            "-o",
            &tmp_path.to_string_lossy(),
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| AppError::service_unavailable(format!("Falha ao executar curl: {err}")))?;

    loop {
        if is_download_cancelled(provider, model_id) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(tmp_path);
            return Err(AppError::conflict("Download cancelado pelo usuário"));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    let _ = std::fs::remove_file(tmp_path);
                    return Err(AppError::service_unavailable(
                        "Falha ao baixar arquivo do modelo",
                    ));
                }
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(150)),
            Err(err) => {
                let _ = child.kill();
                let _ = std::fs::remove_file(tmp_path);
                return Err(AppError::service_unavailable(format!(
                    "Erro ao aguardar download: {err}"
                )));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn download_to_file_with_progress(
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
            diagnostic: None,
        },
    );

    let url_owned = url.to_owned();
    let tmp_for_curl = tmp.clone();
    let provider_for_cancel = provider.to_owned();
    let id_for_cancel = model_id.to_owned();
    let mut download_handle = tokio::task::spawn_blocking(move || {
        run_cancellable_curl(
            &url_owned,
            &tmp_for_curl,
            &provider_for_cancel,
            &id_for_cancel,
        )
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
                diagnostic: None,
                    },
                );
            }
        }
    };

    curl_result?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

pub(super) async fn install_vosk_from_url(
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
            diagnostic: None,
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

pub(super) async fn install_piper_from_urls(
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
