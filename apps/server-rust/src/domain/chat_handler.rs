use serde_json::json;
use tokio::sync::mpsc;

use crate::app::AppState;
use crate::domain::commands::{help_message, parse_chat_command};
use crate::infrastructure::repositories::events::EventsRepository;
use crate::infrastructure::repositories::soundboard::SoundboardRepository;
use crate::infrastructure::teamspeak::protocol::connection::TsLiveEvent;
use crate::shared::pagination::Pagination;

/// Spawns the live `TeamSpeak` event dispatcher task that handles:
/// - `DirectoryUpdated` -> broadcasts `teamspeak.channels.updated` on WebSocket
/// - `Disconnected` -> marks bot disconnected and broadcasts `bot.disconnected` + `auto_channel.status`
/// - `TextMessage` -> parses and executes native & custom chat commands, replying in `TeamSpeak`
pub fn spawn_teamspeak_event_dispatcher(state: AppState) {
    let (tx, mut rx) = mpsc::unbounded_channel::<TsLiveEvent>();
    state.teamspeak.set_event_sender(tx);

    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                TsLiveEvent::DirectoryUpdated(channels) => {
                    if let Ok(val) = serde_json::to_value(&channels) {
                        state.broadcast("teamspeak.channels.updated", val);
                    }
                }
                TsLiveEvent::UserPresence { kind, user } => {
                    if let Err(error) = dispatch_sound_event(&state, kind, &user) {
                        tracing::warn!(%error, "Falha ao enfileirar sons de evento");
                    }
                }
                TsLiveEvent::Disconnected => {
                    state.teamspeak_video.on_teamspeak_disconnected().await;
                    let was_connected = state.teamspeak.status().connected;
                    if was_connected {
                        let status = state.teamspeak.mark_disconnected(None);
                        if let Ok(val) = serde_json::to_value(&status) {
                            state.broadcast("bot.disconnected", val);
                        }
                        let cfg = state.settings.auto_channel();
                        let ac = state.auto_channel.status(&cfg, false, None, None);
                        if let Ok(val) = serde_json::to_value(&ac) {
                            state.broadcast("auto_channel.status", val);
                        }
                    }
                }
                TsLiveEvent::StreamNotification(notif) => {
                    state
                        .teamspeak_video
                        .handle_notification(&state, notif)
                        .await;
                }
                TsLiveEvent::TextMessage {
                    invoker_id,
                    invoker_uid,
                    invoker_name,
                    message,
                    target_mode,
                } => {
                    let reply = handle_chat_message(
                        &state,
                        ChatOrigin::TeamSpeak(invoker_id),
                        &invoker_uid,
                        &invoker_name,
                        &message,
                    )
                    .await;
                    if let Some(text) = reply
                        && let Err(err) = state
                            .teamspeak
                            .reply_text(target_mode, invoker_id, &text)
                            .await
                    {
                        tracing::warn!(error = %err, "failed to send TeamSpeak chat reply");
                    }
                }
            }
        }
    });
}

pub fn dispatch_sound_event(
    state: &AppState,
    kind: &str,
    user: &crate::infrastructure::teamspeak::client::TsUser,
) -> crate::shared::error::AppResult<()> {
    let repository = EventsRepository::new(state.db.clone());
    for event in repository.list()?.into_iter().filter(|event| {
        event.enabled != 0
            && event.event_type == kind
            && event.target_uid.as_ref().is_none_or(|uid| *uid == user.uid)
            && event
                .channel_id
                .as_ref()
                .is_none_or(|channel| *channel == user.channel_id)
    }) {
        if let Err(error) = state.playback.enqueue_sound(
            event.sound_id,
            None,
            user.uid.clone(),
            Some(user.name.clone()),
            "event".to_owned(),
        ) {
            tracing::warn!(event_id = event.id, %error, "Falha ao enfileirar som de evento");
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ChatOrigin {
    TeamSpeak(u64),
    Discord { can_manage_playback: bool },
}

/// Dispatches a command from an authenticated Discord guild message.
///
/// The adapter must first check the caller's channel permissions and resolve
/// voice membership. Connection commands are handled by that adapter.
pub async fn handle_discord_chat_message(
    state: &AppState,
    guild_id: std::num::NonZeroU64,
    user_id: std::num::NonZeroU64,
    name: &str,
    message: &str,
    can_manage_playback: bool,
) -> crate::shared::error::AppResult<Option<String>> {
    let prefix = state.settings.application().prefix;
    if parse_chat_command(message, &prefix).is_none() {
        return Ok(None);
    }
    crate::infrastructure::repositories::discord::record_guild(&state.db, guild_id)?;
    let identity = format!("discord:{guild_id}:{user_id}");
    Ok(handle_chat_message(
        state,
        ChatOrigin::Discord {
            can_manage_playback,
        },
        &identity,
        name,
        message,
    )
    .await)
}

#[allow(clippy::too_many_lines)]
async fn handle_chat_message(
    state: &AppState,
    origin: ChatOrigin,
    sender_uid: &str,
    invoker_name: &str,
    message: &str,
) -> Option<String> {
    let app_cfg = state.settings.application();
    let parsed = parse_chat_command(message, &app_cfg.prefix)?;
    let repo = SoundboardRepository::new(state.db.clone());
    let arg_text = parsed.args.join(" ");

    let discord = matches!(origin, ChatOrigin::Discord { .. });
    if matches!(
        origin,
        ChatOrigin::Discord {
            can_manage_playback: false
        }
    ) && matches!(
        parsed.command.as_str(),
        "stop"
            | "pause"
            | "resume"
            | "skip"
            | "previous"
            | "shuffle"
            | "repeat"
            | "seek"
            | "volume"
            | "clearqueue"
    ) {
        return Some("Você não tem permissão para controlar a reprodução.".to_owned());
    }

    match parsed.command.as_str() {
        "help" => {
            let custom: Vec<(String, String)> = repo
                .list_commands()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.enabled != 0)
                .map(|c| (c.trigger, c.name))
                .collect();
            Some(help_message(&app_cfg.prefix, &custom))
        }
        "sons" => {
            let sounds = repo.list_sounds().unwrap_or_default();
            if sounds.is_empty() {
                Some("Nenhum som cadastrado.".to_owned())
            } else {
                let list: Vec<String> = sounds
                    .into_iter()
                    .map(|s| format!("• {} ({}s)", s.name, s.duration_ms.unwrap_or(0) / 1000))
                    .collect();
                Some(format!("Sons cadastrados:\n{}", list.join("\n")))
            }
        }
        "play" => {
            if arg_text.trim().is_empty() {
                return Some(format!("Use: {} play <nome do som>", app_cfg.prefix));
            }
            let query = arg_text.trim().to_ascii_lowercase();
            let sounds = repo.list_sounds().unwrap_or_default();
            let matched = sounds
                .into_iter()
                .find(|s| s.name.to_ascii_lowercase().contains(&query));
            if let Some(sound) = matched {
                let target = if discord {
                    crate::domain::history::MediaTarget::Discord
                } else {
                    crate::domain::history::MediaTarget::TeamSpeak
                };
                match state.playback.enqueue_sound_for(
                    sound.id,
                    None,
                    sender_uid.to_owned(),
                    Some(invoker_name.to_owned()),
                    if discord { "api" } else { "teamspeak" }.to_owned(),
                    target,
                ) {
                    Ok(_) => Some(format!("Adicionado à fila: {}", sound.name)),
                    Err(err) => Some(format!("Erro ao reproduzir: {err}")),
                }
            } else if discord {
                let settings = state.voice.repo().get_settings().unwrap_or_default();
                let params =
                    crate::infrastructure::repositories::voice_triggers::VoiceActionParameters {
                        query: Some(arg_text),
                        ..Default::default()
                    };
                Some(
                    match crate::domain::voice::actions::ActionDispatcher::dispatch(
                        state,
                        "music.play",
                        &params,
                        &settings,
                        sender_uid,
                        Some(invoker_name.to_owned()),
                    )
                    .await
                    {
                        Ok(_) => "Música adicionada à fila.".to_owned(),
                        Err(_) => "Não consegui adicionar essa música. Confira o nome ou o link."
                            .to_owned(),
                    },
                )
            } else {
                Some(format!("Som não encontrado: {arg_text}"))
            }
        }
        "stop" => {
            let vs = state.voice.repo().get_settings().unwrap_or_default();
            let _ = crate::domain::voice::actions::ActionDispatcher::dispatch(
                state,
                "playback.stop",
                &crate::infrastructure::repositories::voice_triggers::VoiceActionParameters::default(),
                &vs,
                sender_uid,
                Some(invoker_name.to_owned()),
            )
            .await;
            Some("Reprodução interrompida.".to_owned())
        }
        "pause" => {
            let vs = state.voice.repo().get_settings().unwrap_or_default();
            let _ = crate::domain::voice::actions::ActionDispatcher::dispatch(
                state,
                "music.pause",
                &crate::infrastructure::repositories::voice_triggers::VoiceActionParameters::default(),
                &vs,
                sender_uid,
                Some(invoker_name.to_owned()),
            )
            .await;
            Some("Reprodução pausada.".to_owned())
        }
        "resume" => {
            let vs = state.voice.repo().get_settings().unwrap_or_default();
            let _ = crate::domain::voice::actions::ActionDispatcher::dispatch(
                state,
                "music.resume",
                &crate::infrastructure::repositories::voice_triggers::VoiceActionParameters::default(),
                &vs,
                sender_uid,
                Some(invoker_name.to_owned()),
            )
            .await;
            Some("Reprodução retomada.".to_owned())
        }
        "skip" => {
            let vs = state.voice.repo().get_settings().unwrap_or_default();
            let _ = crate::domain::voice::actions::ActionDispatcher::dispatch(
                state,
                "music.skip",
                &crate::infrastructure::repositories::voice_triggers::VoiceActionParameters::default(),
                &vs,
                sender_uid,
                Some(invoker_name.to_owned()),
            )
            .await;
            Some("Áudio pulado.".to_owned())
        }
        "previous" => {
            let prev = state.playback.previous();
            state.broadcast("playback.previous", json!({ "current": prev }));
            Some("Voltando para o áudio anterior.".to_owned())
        }
        "shuffle" => {
            let _ = state.playback.queue_repo().shuffle();
            Some("Fila embaralhada.".to_owned())
        }
        "repeat" => {
            let mode = state.playback.cycle_repeat();
            state.broadcast("playback.repeat", json!({ "repeat": mode }));
            Some(format!("Modo de repetição: {mode:?}"))
        }
        "seek" => {
            let Some(secs) = parsed.args.first().and_then(|v| v.parse::<u64>().ok()) else {
                return Some(format!("Use: {} seek <segundos>", app_cfg.prefix));
            };
            state.playback.seek(secs.saturating_mul(1000));
            Some(format!("Avançado para {secs}s."))
        }
        "volume" => {
            let Some(vol) = parsed.args.first().and_then(|v| v.parse::<u8>().ok()) else {
                let current = state.playback.status().volume;
                return Some(format!("Volume atual: {current}%"));
            };
            if vol > 100 {
                return Some("Volume deve estar entre 0 e 100.".to_owned());
            }
            let updated = state.playback.set_volume(vol);
            state.broadcast("playback.volume", json!({ "volume": updated }));
            Some(format!("Volume ajustado para {updated}%."))
        }
        "join" => {
            let ChatOrigin::TeamSpeak(invoker_id) = origin else {
                return None;
            };
            let user_cid = state
                .teamspeak
                .users()
                .into_iter()
                .find(|u| u.id == invoker_id)
                .map(|u| u.channel_id);
            let Some(cid) = user_cid else {
                return Some("Não foi possível localizar o seu canal.".to_owned());
            };
            match state.teamspeak.join_channel(&cid).await {
                Ok(status) => {
                    state.broadcast("bot.channel.changed", json!(status));
                    Some("Entrei no seu canal.".to_owned())
                }
                Err(err) => Some(format!("Erro ao entrar no canal: {err}")),
            }
        }
        "leave" => {
            if discord {
                return None;
            }
            let default_ch = app_cfg.channel;
            let ignored = state.settings.auto_channel().ignored_channels;
            let home = crate::domain::auto_channel::resolve_home_channel(
                &state.teamspeak.channels(),
                &default_ch,
                &ignored,
            );
            let Some(ch) = home else {
                return Some("Nenhum canal disponível para retorno.".to_owned());
            };
            match state.teamspeak.join_channel(&ch.id).await {
                Ok(status) => {
                    state.broadcast("bot.channel.changed", json!(status));
                    Some(format!("Voltei para o canal {}.", ch.name))
                }
                Err(err) => Some(format!("Erro ao voltar ao canal padrão: {err}")),
            }
        }
        "queue" => {
            let page = state.playback.queue_repo().list(Pagination {
                page: 1,
                limit: 10,
                offset: 0,
            });
            match page {
                Ok(p) if p.data.is_empty() => Some("A fila está vazia.".to_owned()),
                Ok(p) => {
                    let lines: Vec<String> = p
                        .data
                        .iter()
                        .enumerate()
                        .map(|(i, item)| {
                            let title = item
                                .get("title")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("item");
                            format!("{}. {title}", i + 1)
                        })
                        .collect();
                    Some(format!(
                        "Fila ({} itens):\n{}",
                        p.meta.total,
                        lines.join("\n")
                    ))
                }
                Err(err) => Some(format!("Erro ao consultar fila: {err}")),
            }
        }
        "clearqueue" => {
            let _ = state.playback.queue_repo().clear();
            Some("Fila limpa.".to_owned())
        }
        "nowplaying" => {
            let status = state.playback.status();
            if let Some(current) = status.current {
                let title = current
                    .title
                    .unwrap_or_else(|| format!("Som #{}", current.sound_id));
                Some(format!("Tocando agora: {title}"))
            } else {
                Some("Nenhum áudio tocando no momento.".to_owned())
            }
        }
        "status" => {
            if discord {
                return None;
            }
            let bot = state.teamspeak.status();
            let pb = state.playback.status();
            Some(format!(
                "Bot: {} | Canal: {} | Volume: {}% | Uptime: {:.0}s",
                if bot.connected {
                    "conectado"
                } else {
                    "desconectado"
                },
                bot.channel_id.as_deref().unwrap_or("-"),
                pb.volume,
                state.teamspeak.uptime_seconds()
            ))
        }
        custom_trigger => {
            let Ok(commands) = repo.list_commands() else {
                return None;
            };
            let cmd = commands
                .into_iter()
                .find(|c| c.enabled != 0 && c.trigger.eq_ignore_ascii_case(custom_trigger))?;

            if cmd.permission == "admin"
                && matches!(
                    origin,
                    ChatOrigin::Discord {
                        can_manage_playback: false
                    }
                )
            {
                return Some("Você não tem permissão para executar esse comando.".to_owned());
            }
            if let Err(err) =
                state
                    .playback
                    .check_and_record_cooldown(cmd.id, sender_uid, cmd.cooldown_seconds)
            {
                return Some(err.to_string());
            }
            let target = if discord {
                crate::domain::history::MediaTarget::Discord
            } else {
                crate::domain::history::MediaTarget::TeamSpeak
            };
            match state.playback.enqueue_sound_for(
                cmd.sound_id,
                Some(cmd.id),
                sender_uid.to_owned(),
                Some(invoker_name.to_owned()),
                if discord { "api" } else { "chat" }.to_owned(),
                target,
            ) {
                Ok(_) => None,
                Err(err) => Some(format!("Erro ao executar comando: {err}")),
            }
        }
    }
}
