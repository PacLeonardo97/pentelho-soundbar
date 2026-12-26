//! `TeamSpeak` single-message live Discord panel service.
//!
//! - Debounces rapid presence events (1.5s–3s) and deduplicates identical embeds.
//! - Sanitizes channel & user names against ANSI escape injection, code-fence breakouts,
//!   and Discord mentions.
//! - Persists the panel message ID in SQLite (`teamspeak_panel_state`), recovers existing
//!   bot-owned panel messages (including safe `TEAMSPEAK_PANEL_MESSAGE_ID` migration only
//!   when authored by the same bot), and recreates the panel if deleted.
//! - Never posts individual join/leave notifications.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serenity::builder::{
    CreateAllowedMentions, CreateEmbed, CreateEmbedFooter, CreateMessage, EditMessage, GetMessages,
};
use serenity::http::Http;
use serenity::model::id::{ChannelId, MessageId, UserId};
use serenity::model::timestamp::Timestamp;
use tokio::sync::watch;
use utoipa::ToSchema;

use crate::config::env::Environment;
use crate::infrastructure::db::Database;
use crate::infrastructure::teamspeak::panel_query::{
    PanelSshConfig, PanelVoiceChannel, TeamSpeakPresenceSnapshot, run_persistent_ssh_presence_loop,
};

use super::audit::{load_panel_message, save_panel_message};
use super::config::HostAdminConfig;

const PANEL_TITLE: &str = "TeamSpeak — Canais e usuários";
const PANEL_MARKER: &str = "Painel TeamSpeak";
const PANEL_COLOR: u32 = 0x008b_5cf6;
const MAX_ANSI_DESC_LEN: usize = 3700;
const DEBOUNCE_DELAY: Duration = Duration::from_millis(1500);
const MIN_EDIT_SPACING: Duration = Duration::from_secs(3);
const RETRY_EDIT_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamSpeakPanelStatus {
    pub enabled: bool,
    pub configured: bool,
    pub connected: bool,
    pub channel_id: Option<String>,
    pub message_id: Option<String>,
    pub online_users: usize,
    pub channel_count: usize,
    pub last_error: Option<String>,
}

#[derive(Default)]
struct PanelRuntimeState {
    connected: bool,
    message_id: Option<String>,
    online_users: usize,
    channel_count: usize,
    last_error: Option<String>,
    started: bool,
}

#[derive(Clone)]
pub struct TeamSpeakPanelService {
    db: Database,
    config: HostAdminConfig,
    runtime: Arc<RwLock<PanelRuntimeState>>,
    shutdown_tx: Arc<watch::Sender<bool>>,
}

impl TeamSpeakPanelService {
    #[must_use]
    pub fn new(db: Database, config: HostAdminConfig) -> Self {
        let (shutdown_tx, _) = watch::channel(false);
        Self {
            db,
            config,
            runtime: Arc::new(RwLock::new(PanelRuntimeState::default())),
            shutdown_tx: Arc::new(shutdown_tx),
        }
    }

    #[must_use]
    pub fn status(&self) -> TeamSpeakPanelStatus {
        let guard = self
            .runtime
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let configured = self.config.teamspeak_panel_enabled
            && self.config.teamspeak_discord_channel_id.is_some();
        TeamSpeakPanelStatus {
            enabled: self.config.teamspeak_panel_enabled,
            configured,
            connected: guard.connected,
            channel_id: self
                .config
                .teamspeak_discord_channel_id
                .map(|id| id.to_string()),
            message_id: guard.message_id.clone(),
            online_users: guard.online_users,
            channel_count: guard.channel_count,
            last_error: guard.last_error.clone(),
        }
    }

    /// Starts the persistent SSH `ServerQuery` subscriber and Discord single-message updater
    /// once the shared Discord Gateway reaches `ready`. Idempotent across reconnects.
    pub fn start_with_discord(&self, env: &Environment, http: Arc<Http>, bot_user_id: UserId) {
        if !self.config.teamspeak_panel_enabled {
            return;
        }
        let Some(discord_channel_id) = self.config.teamspeak_discord_channel_id else {
            self.set_error("TEAMSPEAK_DISCORD_CHANNEL_ID não configurado.");
            return;
        };

        let ssh_cfg = PanelSshConfig {
            host: env.ts_query_host.clone(),
            port: env.ts_query_port,
            server_id: env.ts_query_server_id,
            username: env.ts_query_user.clone(),
            password: env.ts_query_password.clone(),
            fingerprint: env.ts_query_host_fingerprint.clone(),
        };
        if let Err(err) = ssh_cfg.validate() {
            tracing::error!(error = %err, "[TEAMSPEAK PANEL] cannot start panel");
            self.set_error(&err);
            return;
        }

        {
            let mut guard = self
                .runtime
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.started {
                return;
            }
            guard.started = true;
            guard.last_error = None;
        }

        let (snapshot_tx, mut snapshot_rx) =
            watch::channel::<Option<TeamSpeakPresenceSnapshot>>(None);
        let shutdown_rx = self.shutdown_tx.subscribe();
        tokio::spawn(async move {
            run_persistent_ssh_presence_loop(ssh_cfg, snapshot_tx, shutdown_rx).await;
        });

        let service = self.clone();
        let mut loop_shutdown = self.shutdown_tx.subscribe();
        let channel = ChannelId::new(discord_channel_id);
        let configured_msg_id = self.config.teamspeak_panel_message_id.map(MessageId::new);

        tokio::spawn(async move {
            let mut active_message_id: Option<MessageId> = None;
            let mut last_payload_sig = String::new();
            let mut next_allowed = tokio::time::Instant::now();

            loop {
                tokio::select! {
                    _ = loop_shutdown.changed() => {
                        if *loop_shutdown.borrow() {
                            break;
                        }
                    }
                    res = snapshot_rx.changed() => {
                        if res.is_err() {
                            break;
                        }
                        // Debounce bursty join/leave/channel events before editing Discord.
                        tokio::time::sleep(DEBOUNCE_DELAY).await;
                        let now = tokio::time::Instant::now();
                        if now < next_allowed {
                            tokio::time::sleep(next_allowed.saturating_duration_since(now)).await;
                        }
                        let snapshot = snapshot_rx.borrow_and_update().clone();
                        service.update_runtime_counts(snapshot.as_ref());

                        let (embed, sig) = build_panel_embed(snapshot.as_ref());
                        if active_message_id.is_some() && sig == last_payload_sig {
                            continue;
                        }

                        match service
                            .upsert_panel_message(
                                &http,
                                channel,
                                bot_user_id,
                                configured_msg_id,
                                &mut active_message_id,
                                embed,
                            )
                            .await
                        {
                            Ok(msg_id) => {
                                last_payload_sig = sig;
                                next_allowed = tokio::time::Instant::now() + MIN_EDIT_SPACING;
                                service.set_message_ok(&msg_id.get().to_string());
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "[TEAMSPEAK PANEL] failed to update Discord panel");
                                service.set_error(&err);
                                next_allowed = tokio::time::Instant::now() + RETRY_EDIT_BACKOFF;
                            }
                        }
                    }
                }
            }
        });
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    fn update_runtime_counts(&self, snapshot: Option<&TeamSpeakPresenceSnapshot>) {
        let mut guard = self
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(s) = snapshot {
            guard.connected = true;
            guard.online_users = s.clients.len();
            guard.channel_count = s.channels.len();
        } else {
            guard.connected = false;
            guard.online_users = 0;
        }
    }

    fn set_message_ok(&self, message_id: &str) {
        let mut guard = self
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.message_id = Some(message_id.to_owned());
        guard.last_error = None;
    }

    fn set_error(&self, msg: &str) {
        let mut guard = self
            .runtime
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.last_error = Some(msg.to_owned());
    }

    #[allow(clippy::too_many_lines)]
    async fn upsert_panel_message(
        &self,
        http: &Http,
        channel: ChannelId,
        bot_user_id: UserId,
        configured_msg_id: Option<MessageId>,
        active_message_id: &mut Option<MessageId>,
        embed: CreateEmbed,
    ) -> Result<MessageId, String> {
        let channel_str = channel.get().to_string();
        let bot_str = bot_user_id.get().to_string();

        if active_message_id.is_none() {
            // 1. Check explicitly configured legacy ID (adopt ONLY if authored by this bot, not a webhook).
            let mut candidates: Vec<MessageId> = Vec::new();
            if let Some(cfg_id) = configured_msg_id {
                candidates.push(cfg_id);
            }
            // 2. Check persisted SQLite message ID.
            if let Ok(Some(persisted)) = load_panel_message(&self.db, &channel_str)
                && let Ok(parsed) = persisted.message_id.parse::<u64>()
            {
                let mid = MessageId::new(parsed);
                if !candidates.contains(&mid) {
                    candidates.push(mid);
                }
            }

            for candidate_id in candidates {
                match channel.message(http, candidate_id).await {
                    Ok(msg) => {
                        if msg.author.id == bot_user_id && msg.webhook_id.is_none() {
                            *active_message_id = Some(msg.id);
                            break;
                        }
                        tracing::info!(
                            message_id = candidate_id.get(),
                            "[TEAMSPEAK PANEL] ignoring configured/persisted message not owned by this bot"
                        );
                    }
                    Err(err) => {
                        if !is_unknown_message_error(&err) {
                            return Err(format!("Falha ao consultar mensagem do painel: {err}"));
                        }
                    }
                }
            }

            // 3. Scan last 100 messages for a previous panel authored by this bot.
            if active_message_id.is_none() {
                let history = channel
                    .messages(http, GetMessages::new().limit(100))
                    .await
                    .map_err(|err| format!("Falha ao ler histórico do canal Discord: {err}"))?;
                if let Some(found) = history.into_iter().find(|m| {
                    m.author.id == bot_user_id
                        && m.webhook_id.is_none()
                        && m.embeds.iter().any(|e| {
                            e.title.as_deref() == Some(PANEL_TITLE)
                                || e.footer
                                    .as_ref()
                                    .is_some_and(|f| f.text.contains(PANEL_MARKER))
                        })
                }) {
                    *active_message_id = Some(found.id);
                }
            }
        }

        let no_mentions = CreateAllowedMentions::new().empty_users().empty_roles();
        if let Some(msg_id) = *active_message_id {
            match channel
                .edit_message(
                    http,
                    msg_id,
                    EditMessage::new()
                        .content("")
                        .embed(embed.clone())
                        .allowed_mentions(no_mentions.clone()),
                )
                .await
            {
                Ok(edited) => {
                    let _ = save_panel_message(
                        &self.db,
                        &channel_str,
                        &edited.id.get().to_string(),
                        &bot_str,
                    );
                    return Ok(edited.id);
                }
                Err(err) if is_unknown_message_error(&err) => {
                    // Message was deleted in Discord — clear reference and recreate below.
                    *active_message_id = None;
                }
                Err(err) => {
                    return Err(format!("Falha ao editar painel TeamSpeak: {err}"));
                }
            }
        }

        let created = channel
            .send_message(
                http,
                CreateMessage::new()
                    .embed(embed)
                    .allowed_mentions(no_mentions),
            )
            .await
            .map_err(|err| format!("Falha ao criar painel TeamSpeak no Discord: {err}"))?;
        *active_message_id = Some(created.id);
        let _ = save_panel_message(
            &self.db,
            &channel_str,
            &created.id.get().to_string(),
            &bot_str,
        );
        Ok(created.id)
    }
}

fn is_unknown_message_error(err: &serenity::Error) -> bool {
    let text = err.to_string();
    text.contains("10008") || text.contains("Unknown Message")
}

/// Sanitizes user/channel labels so they cannot inject ANSI escapes, code fences, or newlines.
#[must_use]
pub fn sanitize_panel_label(value: &str) -> String {
    value
        .chars()
        .filter(|&ch| {
            let code = ch as u32;
            code >= 32 && !(127..=159).contains(&code) && ch != '`'
        })
        .take(100)
        .collect()
}

/// Builds the `TeamSpeak` panel embed and a deterministic deduplication signature.
pub fn build_panel_embed(snapshot: Option<&TeamSpeakPresenceSnapshot>) -> (CreateEmbed, String) {
    let Some(snap) = snapshot else {
        let desc = "🟠 Reconectando ao TeamSpeak. A lista de participantes está temporariamente indisponível.";
        let footer = PANEL_MARKER.to_owned();
        let sig = format!("{PANEL_TITLE}|{desc}|{footer}");
        let embed = CreateEmbed::new()
            .color(PANEL_COLOR)
            .title(PANEL_TITLE)
            .description(desc)
            .footer(CreateEmbedFooter::new(footer))
            .timestamp(Timestamp::now());
        return (embed, sig);
    };

    let mut channels: Vec<PanelVoiceChannel> = snap.channels.clone();
    for user in &snap.clients {
        if !channels.iter().any(|c| c.id == user.channel_id) {
            channels.push(PanelVoiceChannel {
                id: user.channel_id.clone(),
                parent_id: "0".to_owned(),
                name: format!("Canal {}", user.channel_id),
            });
        }
    }

    let mut lines = Vec::new();
    for channel in &channels {
        let users: Vec<_> = snap
            .clients
            .iter()
            .filter(|u| u.channel_id == channel.id)
            .collect();
        lines.push(format!(
            "{} ({})",
            sanitize_panel_label(&channel.name),
            users.len()
        ));
        if users.is_empty() {
            lines.push("  — vazio".to_owned());
        } else {
            for user in users {
                let mut icons = Vec::new();
                if user.output_muted {
                    icons.push("🔇");
                }
                if user.input_muted {
                    icons.push("🎤");
                }
                if user.away {
                    icons.push("💤");
                }
                let suffix = if icons.is_empty() {
                    String::new()
                } else {
                    format!(" {}", icons.join(" "))
                };
                lines.push(format!(
                    "  • \u{1b}[32m{}\u{1b}[0m{suffix}",
                    sanitize_panel_label(&user.nickname)
                ));
            }
        }
        lines.push(String::new());
    }

    let mut body = String::new();
    for line in lines {
        if body.len() + line.len() + 1 > MAX_ANSI_DESC_LEN {
            body.push_str("… painel resumido: limite de tamanho do Discord.\n");
            break;
        }
        body.push_str(&line);
        body.push('\n');
    }
    if body.is_empty() {
        body.push_str("Nenhum canal encontrado.\n");
    }

    let desc = format!("```ansi\n{body}```");
    let footer = format!(
        "{} usuários online • {} canais • {PANEL_MARKER}",
        snap.clients.len(),
        channels.len()
    );
    let sig = format!("{PANEL_TITLE}|{desc}|{footer}");
    let embed = CreateEmbed::new()
        .color(PANEL_COLOR)
        .title(PANEL_TITLE)
        .description(desc)
        .footer(CreateEmbedFooter::new(footer))
        .timestamp(Timestamp::now());
    (embed, sig)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::teamspeak::panel_query::PanelVoiceClient;

    #[test]
    fn sanitizes_ansi_and_backticks_in_panel_labels() {
        let dirty = "\x1b[31mEvil```Name\nLine2";
        let clean = sanitize_panel_label(dirty);
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('`'));
        assert!(!clean.contains('\n'));
    }

    #[test]
    fn builds_deduplicable_embed_for_snapshot_and_reconnecting() {
        let (_, sig_disconnected) = build_panel_embed(None);
        assert!(sig_disconnected.contains("Reconectando"));

        let snap = TeamSpeakPresenceSnapshot {
            channels: vec![PanelVoiceChannel {
                id: "1".to_owned(),
                parent_id: "0".to_owned(),
                name: "Lobby".to_owned(),
            }],
            clients: vec![PanelVoiceClient {
                id: "10".to_owned(),
                nickname: "Leo".to_owned(),
                channel_id: "1".to_owned(),
                input_muted: true,
                output_muted: false,
                away: true,
            }],
        };
        let (_, sig1) = build_panel_embed(Some(&snap));
        let (_, sig2) = build_panel_embed(Some(&snap));
        assert_eq!(sig1, sig2);
        assert!(sig1.contains("Leo"));
        assert!(sig1.contains("🎤 💤"));
        assert!(sig1.contains("1 usuários online"));
    }
}
