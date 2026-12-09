use rusqlite::OptionalExtension;
use serde_json::json;

use crate::app::AppState;
use crate::config::settings::ApplicationSettings;
use crate::domain::voice::templates::{
    ResolvedActionContext, commercial_provider_name, render_safe_template,
};
use crate::infrastructure::music_provider::{
    classify_music_url, resolve_with_ytdlp, search_with_ytdlp,
};
use crate::infrastructure::repositories::music::MusicRepository;
use crate::infrastructure::repositories::soundboard::SoundboardRepository;
use crate::infrastructure::repositories::video::VideoRepository;
use crate::infrastructure::repositories::voice_triggers::{
    VoiceActionParameters, VoiceSettings, VoiceTriggerInput,
};
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::Pagination;

pub const SUPPORTED_VOICE_ACTIONS: &[&str] = &[
    "sound.play",
    "music.play",
    "music.pause",
    "music.resume",
    "music.skip",
    "playback.stop",
    "playback.volume",
    "video.play",
    "video.stop",
    "bot.move",
    "tts.speak",
];

/// Registry that validates voice actions and their required parameters.
pub struct ActionRegistry;

impl ActionRegistry {
    #[must_use]
    pub fn is_supported(action: &str) -> bool {
        SUPPORTED_VOICE_ACTIONS.contains(&action)
    }

    pub fn validate_trigger_input(input: &VoiceTriggerInput) -> AppResult<()> {
        let name = input.name.trim();
        if name.len() < 2 || name.len() > 100 {
            return Err(AppError::bad_request(
                "Nome do trigger deve ter entre 2 e 100 caracteres",
            ));
        }
        if input.description.len() > 500 {
            return Err(AppError::bad_request(
                "Descrição do trigger excede 500 caracteres",
            ));
        }
        if input.phrases.is_empty() || input.phrases.iter().all(|p| p.trim().is_empty()) {
            return Err(AppError::bad_request(
                "Informe ao menos uma frase para o trigger",
            ));
        }
        if !Self::is_supported(&input.action) {
            return Err(AppError::bad_request(format!(
                "Ação '{}' não suportada",
                input.action
            )));
        }
        if !(0..=10_000).contains(&input.priority) {
            return Err(AppError::bad_request(
                "Prioridade deve estar entre 0 e 10000",
            ));
        }
        if !(0..=86_400).contains(&input.cooldown_seconds) {
            return Err(AppError::bad_request(
                "Cooldown deve estar entre 0 e 86400 segundos",
            ));
        }
        if !(0.0..=1.0).contains(&input.min_confidence) {
            return Err(AppError::bad_request(
                "Confiança mínima deve estar entre 0 e 1",
            ));
        }
        if input.response_tts.len() > 500 {
            return Err(AppError::bad_request("Resposta TTS excede 500 caracteres"));
        }

        Self::validate_action_parameters(&input.action, &input.parameters)
    }

    pub fn validate_action_parameters(
        action: &str,
        params: &VoiceActionParameters,
    ) -> AppResult<()> {
        match action {
            "sound.play" => {
                if params.sound_id.is_none_or(|id| id <= 0) {
                    return Err(AppError::bad_request(
                        "Ação 'sound.play' exige soundId positivo",
                    ));
                }
            }
            "music.play" | "video.play" => {
                if params.query.as_deref().is_none_or(|q| q.trim().is_empty()) {
                    return Err(AppError::bad_request(format!(
                        "Ação '{action}' exige o parâmetro 'query'"
                    )));
                }
            }
            "playback.volume" => {
                if params.volume.is_none_or(|v| v > 100) {
                    return Err(AppError::bad_request(
                        "Ação 'playback.volume' exige 'volume' entre 0 e 100",
                    ));
                }
            }
            "bot.move" => {
                if params
                    .channel_id
                    .as_deref()
                    .is_none_or(|c| c.trim().is_empty())
                {
                    return Err(AppError::bad_request(
                        "Ação 'bot.move' exige o parâmetro 'channelId'",
                    ));
                }
            }
            "tts.speak" => {
                if params.text.as_deref().is_none_or(|t| t.trim().is_empty()) {
                    return Err(AppError::bad_request(
                        "Ação 'tts.speak' exige o parâmetro 'text'",
                    ));
                }
            }
            "music.pause" | "music.resume" | "music.skip" | "playback.stop" | "video.stop" => {}
            other => {
                return Err(AppError::bad_request(format!(
                    "Ação '{other}' não suportada"
                )));
            }
        }
        Ok(())
    }
}

/// Resolved execution payload produced by [`ActionDispatcher::prepare`] so that both
/// the pre-action TTS confirmation and [`ActionDispatcher::execute`] reuse the exact
/// same validated parameters, provider, and media metadata without duplicate lookups.
#[derive(Debug, Clone)]
pub struct PreparedVoiceAction {
    pub action: String,
    pub context: ResolvedActionContext,
    pub provider_fallback_notice: Option<String>,
    pub requested_by: String,
    pub requested_name: Option<String>,
    pub kind: PreparedActionKind,
}

#[derive(Debug, Clone)]
pub enum PreparedActionKind {
    SoundPlay {
        sound_id: i64,
        sound_name: String,
    },
    MusicPlay {
        track_id: i64,
        title: String,
    },
    MusicPause,
    MusicResume,
    MusicSkip,
    PlaybackStop,
    PlaybackVolume {
        volume: u8,
    },
    VideoPlay {
        video_id: String,
        title: String,
    },
    VideoStop,
    BotMove {
        channel_id: String,
        channel_name: String,
    },
    TtsSpeak {
        text: String,
    },
}

impl PreparedVoiceAction {
    /// Renders the trigger's `response_tts` template using the resolved action context.
    /// Returns `None` when the template is empty or resolves to an empty string.
    #[must_use]
    pub fn render_confirmation(&self, template: &str) -> Option<String> {
        let trimmed = template.trim();
        if trimmed.is_empty() {
            return None;
        }
        let rendered = render_safe_template(trimmed, &self.action, &self.context);
        if rendered.is_empty() {
            return None;
        }
        if let Some(ref notice) = self.provider_fallback_notice {
            Some(format!("{notice} {rendered}"))
        } else {
            Some(rendered)
        }
    }

    /// Formats a privacy-safe phrase for `voice_trigger_history` / `history_entries`
    /// that surfaces the resolved media title (e.g., actual registered song title)
    /// instead of raw `{query}` placeholders.
    #[must_use]
    pub fn history_phrase(&self, matched_template: &str) -> String {
        let mut ctx = self.context.clone();
        // Prefer the real registered track/video title when rendering history labels.
        if let Some(ref title) = self.context.track_title {
            ctx.query = Some(title.clone());
        } else if let Some(ref video_name) = self.context.video_name {
            ctx.query = Some(video_name.clone());
        }
        let rendered = render_safe_template(matched_template, &self.action, &ctx);
        if !rendered.is_empty() && rendered != matched_template {
            return rendered;
        }
        match &self.kind {
            PreparedActionKind::MusicPlay { title, .. }
            | PreparedActionKind::VideoPlay { title, .. } => {
                format!("{matched_template} — {title}")
            }
            PreparedActionKind::SoundPlay { sound_name, .. } => {
                format!("{matched_template} — {sound_name}")
            }
            PreparedActionKind::BotMove { channel_name, .. } => {
                format!("{matched_template} — {channel_name}")
            }
            _ => matched_template.to_owned(),
        }
    }
}

/// Returns enabled music providers in priority order from `ApplicationSettings`.
#[must_use]
pub fn enabled_music_providers(app: &ApplicationSettings) -> Vec<&'static str> {
    let mut list = Vec::with_capacity(3);
    if app.youtube_music_enabled {
        list.push("youtube_music");
    }
    if app.youtube_enabled {
        list.push("youtube");
    }
    if app.spotify_enabled {
        list.push("spotify");
    }
    list
}

/// Maps an action preparation or execution error to a short, deterministic Brazilian
/// Portuguese TTS message (never inventing success or looping errors).
#[must_use]
pub fn spoken_error_for_action(action: &str, err: &AppError) -> &'static str {
    use axum::http::StatusCode;
    let status = match err {
        AppError::Http { status, .. } => Some(*status),
        _ => None,
    };
    match (action, status) {
        (_, Some(StatusCode::FORBIDDEN)) => "Você não possui permissão para executar esse comando.",
        ("music.play", Some(StatusCode::NOT_FOUND)) => "Não encontrei a música solicitada.",
        ("music.play", _) => "Não consegui reproduzir a música.",
        ("video.play", Some(StatusCode::NOT_FOUND)) => "Não encontrei esse vídeo.",
        ("video.play", _) => "Não consegui reproduzir esse vídeo.",
        ("sound.play", Some(StatusCode::NOT_FOUND)) => "Não encontrei esse som.",
        ("sound.play", _) => "Não consegui reproduzir esse som.",
        ("bot.move", _) => "Não consegui mover para esse canal.",
        ("playback.volume", Some(StatusCode::BAD_REQUEST)) => "Volume inválido.",
        _ => "Não consegui executar esse comando.",
    }
}

/// Dispatches matched Voice Trigger actions in two phases (`prepare` -> TTS confirmation -> `execute`),
/// reusing existing application services (`PlaybackManager`, `SoundboardRepository`,
/// `MusicRepository`, `VideoPlayerService`, `TeamSpeakManager`, and `LocalTtsService`).
pub struct ActionDispatcher;

impl ActionDispatcher {
    /// Phase 1: validates parameters, checks provider availability, and resolves the exact
    /// media/sound/video/channel metadata **once** before speaking any TTS confirmation.
    #[allow(clippy::too_many_lines)]
    pub async fn prepare(
        state: &AppState,
        action: &str,
        params: &VoiceActionParameters,
        settings: &VoiceSettings,
        requested_by: &str,
        requested_name: Option<String>,
    ) -> AppResult<PreparedVoiceAction> {
        ActionRegistry::validate_action_parameters(action, params)?;
        let username = requested_name.clone();

        match action {
            "sound.play" => {
                let sound_id = params.sound_id.unwrap_or(0);
                let repo = SoundboardRepository::new(state.db.clone());
                let sound = repo
                    .get_sound(sound_id)?
                    .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        sound_id: Some(sound.id),
                        sound_name: Some(sound.name.clone()),
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: None,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::SoundPlay {
                        sound_id: sound.id,
                        sound_name: sound.name,
                    },
                })
            }
            "music.play" => {
                let app = state.settings.application();
                if !app.music_enabled {
                    return Err(AppError::service_unavailable("Music Player desativado"));
                }
                let providers = enabled_music_providers(&app);
                if providers.is_empty() {
                    return Err(AppError::service_unavailable(
                        "Nenhum provedor de música habilitado nas configurações",
                    ));
                }

                let query = params.query.as_deref().unwrap_or("").trim().to_owned();
                let (track_id, title, artist, resolved_provider, fallback_notice) =
                    resolve_music_track_for_voice(state, &query, &providers).await?;

                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        query: Some(query),
                        provider: Some(commercial_provider_name(&resolved_provider).to_owned()),
                        track_title: Some(title.clone()),
                        artist_name: artist,
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: fallback_notice,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::MusicPlay { track_id, title },
                })
            }
            "music.pause" => Ok(PreparedVoiceAction {
                action: action.to_owned(),
                context: ResolvedActionContext {
                    username,
                    ..ResolvedActionContext::default()
                },
                provider_fallback_notice: None,
                requested_by: requested_by.to_owned(),
                requested_name,
                kind: PreparedActionKind::MusicPause,
            }),
            "music.resume" => Ok(PreparedVoiceAction {
                action: action.to_owned(),
                context: ResolvedActionContext {
                    username,
                    ..ResolvedActionContext::default()
                },
                provider_fallback_notice: None,
                requested_by: requested_by.to_owned(),
                requested_name,
                kind: PreparedActionKind::MusicResume,
            }),
            "music.skip" => Ok(PreparedVoiceAction {
                action: action.to_owned(),
                context: ResolvedActionContext {
                    username,
                    ..ResolvedActionContext::default()
                },
                provider_fallback_notice: None,
                requested_by: requested_by.to_owned(),
                requested_name,
                kind: PreparedActionKind::MusicSkip,
            }),
            "playback.stop" => Ok(PreparedVoiceAction {
                action: action.to_owned(),
                context: ResolvedActionContext {
                    username,
                    ..ResolvedActionContext::default()
                },
                provider_fallback_notice: None,
                requested_by: requested_by.to_owned(),
                requested_name,
                kind: PreparedActionKind::PlaybackStop,
            }),
            "playback.volume" => {
                let volume = params.volume.unwrap_or(50).min(100);
                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        volume: Some(volume),
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: None,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::PlaybackVolume { volume },
                })
            }
            "video.play" => {
                let query = params.query.as_deref().unwrap_or("").trim().to_owned();
                let repo = VideoRepository::new(state.db.clone());
                let page = repo.list(
                    Pagination {
                        page: 1,
                        limit: 1,
                        offset: 0,
                    },
                    Some(&query),
                )?;
                let matched = page.data.into_iter().next().ok_or_else(|| {
                    AppError::not_found(format!(
                        "Nenhum vídeo encontrado na biblioteca para '{query}'"
                    ))
                })?;
                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        query: Some(query),
                        video_id: Some(matched.id.clone()),
                        video_name: Some(matched.title.clone()),
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: None,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::VideoPlay {
                        video_id: matched.id,
                        title: matched.title,
                    },
                })
            }
            "video.stop" => Ok(PreparedVoiceAction {
                action: action.to_owned(),
                context: ResolvedActionContext {
                    username,
                    ..ResolvedActionContext::default()
                },
                provider_fallback_notice: None,
                requested_by: requested_by.to_owned(),
                requested_name,
                kind: PreparedActionKind::VideoStop,
            }),
            "bot.move" => {
                let channel_id = params.channel_id.as_deref().unwrap_or("").trim().to_owned();
                let channels = state.teamspeak.channels();
                let channel_name = channels
                    .into_iter()
                    .find(|c| c.id == channel_id)
                    .map_or_else(|| channel_id.clone(), |c| c.name);
                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        channel_id: Some(channel_id.clone()),
                        channel_name: Some(channel_name.clone()),
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: None,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::BotMove {
                        channel_id,
                        channel_name,
                    },
                })
            }
            "tts.speak" => {
                if !settings.tts_enabled {
                    return Err(AppError::conflict(
                        "TTS local está desabilitado nas configurações de voz",
                    ));
                }
                let text = params.text.as_deref().unwrap_or("").trim().to_owned();
                Ok(PreparedVoiceAction {
                    action: action.to_owned(),
                    context: ResolvedActionContext {
                        text: Some(text.clone()),
                        username,
                        ..ResolvedActionContext::default()
                    },
                    provider_fallback_notice: None,
                    requested_by: requested_by.to_owned(),
                    requested_name,
                    kind: PreparedActionKind::TtsSpeak { text },
                })
            }
            other => Err(AppError::bad_request(format!(
                "Ação '{other}' não suportada"
            ))),
        }
    }

    /// Phase 2: executes a previously prepared action (called strictly **after** the
    /// pre-action TTS confirmation has finished playing).
    pub async fn execute(
        state: &AppState,
        prepared: &PreparedVoiceAction,
        settings: &VoiceSettings,
    ) -> AppResult<String> {
        match &prepared.kind {
            PreparedActionKind::SoundPlay {
                sound_id,
                sound_name,
            } => {
                state.playback.enqueue_sound(
                    *sound_id,
                    None,
                    prepared.requested_by.clone(),
                    prepared.requested_name.clone(),
                    "teamspeak".to_owned(),
                )?;
                state.broadcast("queue.updated", json!({}));
                Ok(format!("Som '{sound_name}' adicionado à fila"))
            }
            PreparedActionKind::MusicPlay { track_id, title } => {
                state.playback.enqueue_music(
                    *track_id,
                    prepared.requested_by.clone(),
                    prepared.requested_name.clone(),
                    "teamspeak".to_owned(),
                )?;
                state.broadcast("queue.updated", json!({}));
                state.prefetch.sync(state);
                Ok(format!("Música '{title}' adicionada à fila"))
            }
            PreparedActionKind::MusicPause => {
                let paused = state.playback.pause();
                state.broadcast("playback.paused", json!({ "paused": paused }));
                Ok("Reprodução pausada".to_owned())
            }
            PreparedActionKind::MusicResume => {
                let paused = state.playback.resume();
                state.broadcast("playback.resumed", json!({ "paused": paused }));
                Ok("Reprodução retomada".to_owned())
            }
            PreparedActionKind::MusicSkip => {
                state.playback.skip();
                state.broadcast("playback.skipped", json!({}));
                Ok("Faixa pulada".to_owned())
            }
            PreparedActionKind::PlaybackStop => {
                state.playback.stop();
                state.broadcast("playback.stopped", json!({}));
                Ok("Reprodução parada".to_owned())
            }
            PreparedActionKind::PlaybackVolume { volume } => {
                let applied = state.playback.set_volume(*volume);
                state.broadcast("playback.volume.changed", json!(applied));
                Ok(format!("Volume ajustado para {applied}%"))
            }
            PreparedActionKind::VideoPlay { video_id, title } => {
                Ok(format!("Vídeo '{title}' localizado (ID: {video_id})"))
            }
            PreparedActionKind::VideoStop => {
                state.video_player.stop();
                state.broadcast("video:status", json!(state.video_player.status()));
                Ok("Reprodução de vídeo parada".to_owned())
            }
            PreparedActionKind::BotMove {
                channel_id,
                channel_name,
            } => {
                state.teamspeak.join_channel(channel_id).await?;
                state.broadcast("bot.status", json!(state.teamspeak.status()));
                Ok(format!("Bot movido para o canal {channel_name}"))
            }
            PreparedActionKind::TtsSpeak { text } => {
                let res = state.voice.synthesize_tts_with_fallback(text, settings)?;
                let wav_path = res.wav_path.clone();
                if state.teamspeak.status().connected {
                    let play_res =
                        crate::domain::voice::streamforge_adapter::play_tts_wav_to_teamspeak(
                            state,
                            &wav_path,
                            settings.tts_volume,
                        )
                        .await;
                    let _ = std::fs::remove_file(&wav_path);
                    play_res?;
                    return Ok(format!(
                        "TTS reproduzido no TeamSpeak ({} ms)",
                        res.latency_ms
                    ));
                }
                Ok(format!(
                    "TTS sintetizado localmente em {} ({} ms)",
                    res.wav_path.display(),
                    res.latency_ms
                ))
            }
        }
    }

    /// Convenience wrapper that runs `prepare` followed immediately by `execute`
    /// (used by the HTTP simulator and direct tests).
    pub async fn dispatch(
        state: &AppState,
        action: &str,
        params: &VoiceActionParameters,
        settings: &VoiceSettings,
        requested_by: &str,
        requested_name: Option<String>,
    ) -> AppResult<String> {
        let prepared = Self::prepare(
            state,
            action,
            params,
            settings,
            requested_by,
            requested_name,
        )
        .await?;
        Self::execute(state, &prepared, settings).await
    }
}

type ResolvedMusicTuple = (i64, String, Option<String>, String, Option<String>);

async fn resolve_music_track_for_voice(
    state: &AppState,
    query: &str,
    enabled_providers: &[&'static str],
) -> AppResult<ResolvedMusicTuple> {
    let pattern = format!("%{}%", query.to_lowercase());

    // 1. Check local music_tracks cache honoring only currently enabled providers.
    for &provider in enabled_providers {
        let found: Option<(i64, String, Option<String>, String)> = state.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, title, artist, provider FROM music_tracks \
                 WHERE provider = ?1 AND ( \
                     LOWER(title) LIKE ?2 \
                     OR LOWER(artist) LIKE ?2 \
                     OR LOWER(COALESCE(artist, '') || ' ' || title) LIKE ?2 \
                 ) \
                 ORDER BY id DESC LIMIT 1",
                rusqlite::params![provider, pattern],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
        })?;
        if let Some((id, title, artist, prov)) = found {
            return Ok((id, title, artist, prov, None));
        }
    }

    // 2. Search online using only enabled playable providers (never enabling disabled ones).
    let playable_providers: Vec<&'static str> = enabled_providers
        .iter()
        .copied()
        .filter(|p| matches!(*p, "youtube_music" | "youtube"))
        .collect();
    if playable_providers.is_empty() {
        return Err(AppError::service_unavailable(
            "Nenhum provedor de áudio reproduzível habilitado (habilite YouTube ou YouTube Music)",
        ));
    }

    let search_timeout = state.settings.operational().music_search_timeout_seconds;
    let stream_timeout = state.settings.operational().music_stream_timeout_seconds;
    let primary_provider = playable_providers[0];
    let mut last_err: Option<AppError> = None;

    for (idx, &provider) in playable_providers.iter().enumerate() {
        match search_with_ytdlp(query, provider, 1, search_timeout).await {
            Ok(results) => {
                let Some(top) = results.into_iter().next() else {
                    last_err = Some(AppError::not_found(format!(
                        "Nenhuma música encontrada para '{query}'"
                    )));
                    continue;
                };
                let (kind, url) = classify_music_url(&top.url)?;
                let mut resolved = resolve_with_ytdlp(&url, kind, stream_timeout).await?;
                // Preserve the enabled provider selected for this search.
                provider.clone_into(&mut resolved.provider);
                let repo = MusicRepository::new(state.db.clone());
                let saved = repo.save_track(&resolved)?;
                let fallback_notice = if idx > 0 {
                    Some(format!(
                        "{} indisponível, usando {}.",
                        commercial_provider_name(primary_provider),
                        commercial_provider_name(provider)
                    ))
                } else {
                    None
                };
                return Ok((
                    saved.id,
                    saved.title,
                    saved.artist,
                    saved.provider,
                    fallback_notice,
                ));
            }
            Err(err) => {
                tracing::warn!(provider, error = %err, "music search provider failed; trying next enabled provider if available");
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        AppError::not_found(format!("Nenhuma música encontrada para '{query}'"))
    }))
}
