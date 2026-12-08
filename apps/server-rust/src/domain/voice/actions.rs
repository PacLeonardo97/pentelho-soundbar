use rusqlite::OptionalExtension;
use serde_json::json;

use crate::app::AppState;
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

/// Dispatches matched Voice Trigger actions by reusing existing application services
/// (`PlaybackManager`, `SoundboardRepository`, `MusicRepository`, `VideoPlayerService`,
/// `TeamSpeakManager`, and `LocalTtsService`).
pub struct ActionDispatcher;

impl ActionDispatcher {
    #[allow(clippy::too_many_lines)]
    pub async fn dispatch(
        state: &AppState,
        action: &str,
        params: &VoiceActionParameters,
        settings: &VoiceSettings,
        requested_by: &str,
        requested_name: Option<String>,
    ) -> AppResult<String> {
        ActionRegistry::validate_action_parameters(action, params)?;

        match action {
            "sound.play" => {
                let sound_id = params.sound_id.unwrap_or(0);
                let repo = SoundboardRepository::new(state.db.clone());
                let sound = repo
                    .get_sound(sound_id)?
                    .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
                state.playback.enqueue_sound(
                    sound.id,
                    None,
                    requested_by.to_owned(),
                    requested_name,
                    "teamspeak".to_owned(),
                )?;
                state.broadcast("queue.updated", json!({}));
                Ok(format!("Som '{}' adicionado à fila", sound.name))
            }
            "music.play" => {
                if !state.settings.application().music_enabled {
                    return Err(AppError::service_unavailable("Music Player desativado"));
                }
                let query = params.query.as_deref().unwrap_or("").trim();
                let pattern = format!("%{}%", query.to_lowercase());
                let found: Option<(i64, String)> = state.db.with_conn(|conn| {
                    conn.query_row(
                        "SELECT id, title FROM music_tracks \
                         WHERE LOWER(title) LIKE ?1 OR LOWER(artist) LIKE ?1 \
                         ORDER BY id DESC LIMIT 1",
                        [pattern],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                })?;

                let (track_id, title) = if let Some(local) = found {
                    local
                } else {
                    let search_timeout = state.settings.operational().music_search_timeout_seconds;
                    let results = search_with_ytdlp(query, "all", 1, search_timeout).await?;
                    let top = results.into_iter().next().ok_or_else(|| {
                        AppError::not_found(format!("Nenhuma música encontrada para '{query}'"))
                    })?;
                    let (kind, url) = classify_music_url(&top.url)?;
                    let stream_timeout = state.settings.operational().music_stream_timeout_seconds;
                    let resolved = resolve_with_ytdlp(&url, kind, stream_timeout).await?;
                    let repo = MusicRepository::new(state.db.clone());
                    let saved = repo.save_track(&resolved)?;
                    (saved.id, saved.title)
                };

                state.playback.enqueue_music(
                    track_id,
                    requested_by.to_owned(),
                    requested_name,
                    "teamspeak".to_owned(),
                )?;
                state.broadcast("queue.updated", json!({}));
                state.prefetch.sync(state);
                Ok(format!("Música '{title}' adicionada à fila"))
            }
            "music.pause" => {
                let paused = state.playback.pause();
                state.broadcast("playback.paused", json!({ "paused": paused }));
                Ok("Reprodução pausada".to_owned())
            }
            "music.resume" => {
                let paused = state.playback.resume();
                state.broadcast("playback.resumed", json!({ "paused": paused }));
                Ok("Reprodução retomada".to_owned())
            }
            "music.skip" => {
                state.playback.skip();
                state.broadcast("playback.skipped", json!({}));
                Ok("Faixa pulada".to_owned())
            }
            "playback.stop" => {
                state.playback.stop();
                state.broadcast("playback.stopped", json!({}));
                Ok("Reprodução parada".to_owned())
            }
            "playback.volume" => {
                let volume = params.volume.unwrap_or(50).min(100);
                let applied = state.playback.set_volume(volume);
                state.broadcast("playback.volume.changed", json!(applied));
                Ok(format!("Volume ajustado para {applied}%"))
            }
            "video.play" => {
                let query = params.query.as_deref().unwrap_or("").trim();
                let repo = VideoRepository::new(state.db.clone());
                let page = repo.list(
                    Pagination {
                        page: 1,
                        limit: 1,
                        offset: 0,
                    },
                    Some(query),
                )?;
                let matched = page.data.into_iter().next().ok_or_else(|| {
                    AppError::not_found(format!(
                        "Nenhum vídeo encontrado na biblioteca para '{query}'"
                    ))
                })?;
                Ok(format!(
                    "Vídeo '{}' localizado (ID: {})",
                    matched.title, matched.id
                ))
            }
            "video.stop" => {
                state.video_player.stop();
                state.broadcast("video:status", json!(state.video_player.status()));
                Ok("Reprodução de vídeo parada".to_owned())
            }
            "bot.move" => {
                let channel_id = params.channel_id.as_deref().unwrap_or("").trim();
                state.teamspeak.join_channel(channel_id).await?;
                state.broadcast("bot.status", json!(state.teamspeak.status()));
                Ok(format!("Bot movido para o canal {channel_id}"))
            }
            "tts.speak" => {
                if !settings.tts_enabled {
                    return Err(AppError::conflict(
                        "TTS local está desabilitado nas configurações de voz",
                    ));
                }
                let text = params.text.as_deref().unwrap_or("").trim().to_owned();
                let res = state.voice.synthesize_tts_with_fallback(&text, settings)?;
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
            other => Err(AppError::bad_request(format!(
                "Ação '{other}' não suportada"
            ))),
        }
    }
}
