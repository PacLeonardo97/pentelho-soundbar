//! Official Discord bot Gateway and DAVE-encrypted voice output adapter backed by
//! `serenity` 0.12 + `songbird` 0.6 (`davey`).
//!
//! Responsibilities:
//! - Authenticate with `DISCORD_BOT_TOKEN` (never exposed to frontend or logs).
//! - Track guilds, voice channels, and user voice presence from Gateway events.
//! - Dispatch text commands to `chat_handler::handle_discord_chat_message` and handle
//!   `!join` / `!leave` + auto-join on playback commands.
//! - Implement [`AudioOutputAdapter`] (`"discord"`) delivering 20 ms 48 kHz stereo Opus
//!   frames from `AudioDistributor` (sounds, music, and video audio tracks) via DCA1
//!   direct Opus passthrough.

pub mod activity_auth;
pub mod dca_stream;
pub mod video_adapter;

pub use self::video_adapter::DiscordVideoAdapter;

use std::collections::HashMap;
use std::future::Future;
use std::num::NonZeroU64;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde::Serialize;
use serenity::async_trait;
use serenity::model::application::Interaction;
use serenity::model::channel::Message;
use serenity::model::gateway::{GatewayIntents, Ready};
use serenity::model::guild::Guild;
use serenity::model::id::{ChannelId, GuildId};
use serenity::model::voice::VoiceState;
use serenity::prelude::{Client, Context, EventHandler};
use songbird::input::{AudioStream, Input, LiveInput};
use songbird::{SerenityInit, Songbird};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::config::discord::DiscordConfig;
use crate::domain::commands::parse_chat_command;
use crate::domain::media::AudioOutputAdapter;
use crate::shared::error::{AppError, AppResult};

use self::dca_stream::live_dca_channel;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscordVoiceChannelInfo {
    pub id: String,
    pub name: String,
    pub user_count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscordGuildInfo {
    pub id: String,
    pub name: String,
    pub voice_channels: Vec<DiscordVoiceChannelInfo>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscordStatus {
    pub enabled: bool,
    pub connected: bool,
    pub bot_username: Option<String>,
    pub active_guild_id: Option<String>,
    pub active_channel_id: Option<String>,
    pub active_channel_name: Option<String>,
    pub guilds: Vec<DiscordGuildInfo>,
    pub last_error: Option<String>,
}

#[derive(Default)]
struct GuildSnapshot {
    name: String,
    voice_channels: HashMap<u64, String>,
    /// Maps Discord `user_id` -> `voice_channel_id` for presence-based auto-join.
    user_voice: HashMap<u64, u64>,
}

#[derive(Default)]
struct DiscordState {
    enabled: bool,
    connected: bool,
    bot_user_id: Option<u64>,
    bot_username: Option<String>,
    active_guild_id: Option<u64>,
    active_channel_id: Option<u64>,
    last_error: Option<String>,
    guilds: HashMap<u64, GuildSnapshot>,
}

struct DiscordInner {
    songbird: Arc<Songbird>,
    state: RwLock<DiscordState>,
    active_tx: Mutex<Option<SyncSender<Arc<[u8]>>>>,
    shutdown: AtomicBool,
}

#[derive(Clone)]
pub struct DiscordManager {
    inner: Arc<DiscordInner>,
}

impl Default for DiscordManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DiscordManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(DiscordInner {
                songbird: Songbird::serenity(),
                state: RwLock::new(DiscordState::default()),
                active_tx: Mutex::new(None),
                shutdown: AtomicBool::new(false),
            }),
        }
    }

    #[must_use]
    pub fn status(&self) -> DiscordStatus {
        let guard = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut guilds: Vec<DiscordGuildInfo> = guard
            .guilds
            .iter()
            .map(|(guild_id, snap)| {
                let mut voice_channels: Vec<DiscordVoiceChannelInfo> = snap
                    .voice_channels
                    .iter()
                    .map(|(ch_id, ch_name)| {
                        let user_count = snap
                            .user_voice
                            .values()
                            .filter(|&&active_ch| active_ch == *ch_id)
                            .count();
                        DiscordVoiceChannelInfo {
                            id: ch_id.to_string(),
                            name: ch_name.clone(),
                            user_count,
                        }
                    })
                    .collect();
                voice_channels.sort_by_key(|a| a.name.to_lowercase());
                DiscordGuildInfo {
                    id: guild_id.to_string(),
                    name: snap.name.clone(),
                    voice_channels,
                }
            })
            .collect();
        guilds.sort_by_key(|a| a.name.to_lowercase());

        let active_channel_name = guard
            .active_guild_id
            .and_then(|gid| guard.guilds.get(&gid))
            .and_then(|snap| {
                guard
                    .active_channel_id
                    .and_then(|cid| snap.voice_channels.get(&cid).cloned())
            });

        DiscordStatus {
            enabled: guard.enabled,
            connected: guard.connected,
            bot_username: guard.bot_username.clone(),
            active_guild_id: guard.active_guild_id.map(|id| id.to_string()),
            active_channel_id: guard.active_channel_id.map(|id| id.to_string()),
            active_channel_name,
            guilds,
            last_error: guard.last_error.clone(),
        }
    }

    #[must_use]
    pub fn has_voice_channel(&self) -> bool {
        let guard = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.active_guild_id.is_some() && guard.active_channel_id.is_some()
    }

    /// Spawns the official Discord Gateway client when `DISCORD_BOT_TOKEN` is configured.
    pub fn spawn_gateway(&self, state: AppState, config: Option<DiscordConfig>) {
        let Some(config) = config else {
            tracing::info!("DISCORD_BOT_TOKEN not configured; Discord adapter remains disabled");
            return;
        };

        {
            let mut guard = self
                .inner
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.enabled = true;
            guard.last_error = None;
        }

        let manager = self.clone();
        tokio::spawn(async move {
            let mut backoff_secs = 5u64;
            while !manager.inner.shutdown.load(Ordering::SeqCst) {
                let intents = GatewayIntents::GUILDS
                    | GatewayIntents::GUILD_VOICE_STATES
                    | GatewayIntents::GUILD_MESSAGES
                    | GatewayIntents::MESSAGE_CONTENT;

                let handler = DiscordGatewayHandler {
                    state: state.clone(),
                    manager: manager.clone(),
                };

                let client_res = Client::builder(config.token(), intents)
                    .event_handler(handler)
                    .register_songbird_with(Arc::clone(&manager.inner.songbird))
                    .await;

                match client_res {
                    Ok(mut client) => {
                        backoff_secs = 5;
                        tracing::info!("connecting to Discord Gateway");
                        if let Err(err) = client.start().await {
                            tracing::warn!(error = %err, "Discord Gateway exited with error");
                            manager.mark_disconnected(Some(format!(
                                "Falha na conexão com o Discord: {err}"
                            )));
                            manager.broadcast_status(&state);
                        }
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "failed to initialize Discord client");
                        manager.mark_disconnected(Some(format!(
                            "Falha ao inicializar cliente Discord: {err}"
                        )));
                        manager.broadcast_status(&state);
                    }
                }

                if manager.inner.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                backoff_secs = (backoff_secs * 2).min(60);
            }
        });
    }

    pub async fn join_channel(
        &self,
        state: &AppState,
        guild_id: NonZeroU64,
        channel_id: NonZeroU64,
    ) -> AppResult<DiscordStatus> {
        if !self.status().connected {
            return Err(AppError::service_unavailable(
                "Bot do Discord ainda não está conectado ao Gateway",
            ));
        }

        let previous_guild = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_guild_id;

        if let Some(prev) = previous_guild
            && prev != guild_id.get()
        {
            let _ = self.inner.songbird.remove(GuildId::new(prev)).await;
        }

        self.clear_stream();

        let join_result = self
            .inner
            .songbird
            .join(
                GuildId::new(guild_id.get()),
                ChannelId::new(channel_id.get()),
            )
            .await;

        match join_result {
            Ok(_call) => {
                let _ =
                    crate::infrastructure::repositories::discord::record_guild(&state.db, guild_id);
                {
                    let mut guard = self
                        .inner
                        .state
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.active_guild_id = Some(guild_id.get());
                    guard.active_channel_id = Some(channel_id.get());
                    guard.last_error = None;
                }
                tracing::info!(
                    guild_id = guild_id.get(),
                    channel_id = channel_id.get(),
                    "joined Discord voice channel with DAVE E2EE"
                );
                let snapshot = self.status();
                self.broadcast_status(state);
                Ok(snapshot)
            }
            Err(err) => {
                let message = format!("Não foi possível entrar no canal de voz do Discord: {err}");
                {
                    let mut guard = self
                        .inner
                        .state
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.last_error = Some(message.clone());
                }
                self.broadcast_status(state);
                Err(AppError::service_unavailable(message))
            }
        }
    }

    pub async fn leave_channel(&self, state: &AppState) -> AppResult<DiscordStatus> {
        let active_guild = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_guild_id;

        self.clear_stream();

        if let Some(guild_id) = active_guild {
            let _ = self.inner.songbird.remove(GuildId::new(guild_id)).await;
        }

        {
            let mut guard = self
                .inner
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active_guild_id = None;
            guard.active_channel_id = None;
        }
        let snapshot = self.status();
        self.broadcast_status(state);
        Ok(snapshot)
    }

    pub async fn shutdown(&self) {
        self.inner.shutdown.store(true, Ordering::SeqCst);
        self.clear_stream();
        let active_guild = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_guild_id;
        if let Some(guild_id) = active_guild {
            let _ = self.inner.songbird.remove(GuildId::new(guild_id)).await;
        }
    }

    fn clear_stream(&self) {
        let mut guard = self
            .inner
            .active_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take();
    }

    fn mark_disconnected(&self, reason: Option<String>) {
        self.clear_stream();
        let mut guard = self
            .inner
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.connected = false;
        guard.active_guild_id = None;
        guard.active_channel_id = None;
        if let Some(err) = reason {
            guard.last_error = Some(err);
        }
    }

    fn broadcast_status(&self, state: &AppState) {
        if let Ok(val) = serde_json::to_value(self.status()) {
            state.broadcast("discord.status", val);
        }
    }

    /// Verifies that `user_id` is currently an active participant in `(guild_id, channel_id)`
    /// via live Discord Gateway voice state (fail-closed: never trusts unverified frontend claims).
    /// When the bot is currently in a specific voice channel, also enforces that the viewer's
    /// `(guild_id, channel_id)` matches the bot's active voice channel.
    pub fn verify_voice_participant(
        &self,
        guild_id: u64,
        channel_id: u64,
        user_id: u64,
    ) -> AppResult<()> {
        let guard = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.connected {
            return Err(AppError::service_unavailable(
                "Gateway do Discord desconectado; não é possível validar a presença no canal de voz",
            ));
        }
        let Some(snap) = guard.guilds.get(&guild_id) else {
            return Err(AppError::forbidden(
                "Servidor do Discord não autorizado para esta Activity",
            ));
        };
        if !snap.voice_channels.contains_key(&channel_id) {
            return Err(AppError::forbidden(
                "Canal de voz do Discord não encontrado ou não autorizado",
            ));
        }
        if snap.user_voice.get(&user_id).copied() != Some(channel_id) {
            return Err(AppError::forbidden(
                "Você precisa estar conectado ao canal de voz correspondente no Discord",
            ));
        }
        if let (Some(active_gid), Some(active_cid)) =
            (guard.active_guild_id, guard.active_channel_id)
            && (active_gid != guild_id || active_cid != channel_id)
        {
            return Err(AppError::forbidden(
                "A transmissão ativa pertence a outro servidor ou canal de voz",
            ));
        }
        drop(guard);
        Ok(())
    }

    /// Records a Gateway voice presence snapshot (used by deterministic integration tests).
    #[doc(hidden)]
    pub fn seed_gateway_voice_presence(
        &self,
        guild_id: u64,
        channel_id: u64,
        user_id: Option<u64>,
        set_bot_active: bool,
    ) {
        let mut guard = self
            .inner
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.enabled = true;
        guard.connected = true;
        let snap = guard.guilds.entry(guild_id).or_default();
        if snap.name.is_empty() {
            snap.name = format!("Guild-{guild_id}");
        }
        snap.voice_channels
            .insert(channel_id, format!("Voice-{channel_id}"));
        if let Some(uid) = user_id {
            snap.user_voice.insert(uid, channel_id);
        }
        if set_bot_active {
            guard.active_guild_id = Some(guild_id);
            guard.active_channel_id = Some(channel_id);
        }
    }

    /// Removes a user from tracked voice presence (used by deterministic integration tests).
    #[doc(hidden)]
    pub fn remove_gateway_voice_presence(&self, guild_id: u64, user_id: u64) {
        let mut guard = self
            .inner
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(snap) = guard.guilds.get_mut(&guild_id) {
            snap.user_voice.remove(&user_id);
        }
    }

    /// Returns `true` if `guild_id` (and optionally `channel_id`) is known to the connected bot
    /// or has been previously authorized and persisted in `discord_guilds`.
    #[must_use]
    pub fn is_guild_authorized(
        &self,
        db: &crate::infrastructure::db::Database,
        guild_id: u64,
        channel_id: Option<u64>,
    ) -> bool {
        let (connected, known_in_gateway) = {
            let guard = self
                .inner
                .state
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let known = guard.guilds.get(&guild_id).is_some_and(|snap| {
                channel_id.is_none_or(|cid| {
                    snap.voice_channels.is_empty() || snap.voice_channels.contains_key(&cid)
                })
            });
            (guard.connected, known)
        };
        if connected {
            return known_in_gateway;
        }
        db.with_conn(|conn| {
            let exists: i64 = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM discord_guilds WHERE guild_id = ?1)",
                rusqlite::params![guild_id.to_string()],
                |row| row.get(0),
            )?;
            Ok(exists == 1)
        })
        .unwrap_or(false)
    }

    fn user_voice_channel(&self, guild_id: u64, user_id: u64) -> Option<NonZeroU64> {
        let guard = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .guilds
            .get(&guild_id)
            .and_then(|snap| snap.user_voice.get(&user_id).copied())
            .and_then(NonZeroU64::new)
    }

    /// Sends a single 20 ms 48 kHz stereo Opus frame to the active Discord voice call.
    pub async fn send_opus_frame(&self, frame: Arc<[u8]>) -> Result<(), String> {
        let Some(guild_id) = self
            .inner
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_guild_id
        else {
            return Ok(());
        };

        // Fast path: push into the already-playing live DCA stream.
        {
            let mut guard = self
                .inner
                .active_tx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(ref tx) = *guard {
                match tx.try_send(Arc::clone(&frame)) {
                    Ok(()) | Err(TrySendError::Full(_)) => return Ok(()),
                    Err(TrySendError::Disconnected(_)) => {
                        guard.take();
                    }
                }
            }
        }

        // Slow path: start a fresh live DCA1 track on the active Songbird call.
        let Some(call_lock) = self.inner.songbird.get(GuildId::new(guild_id)) else {
            return Err("Discord voice call not found for active guild".to_owned());
        };

        let (tx, source) = live_dca_channel();
        let _ = tx.try_send(frame);

        let input = Input::Live(
            LiveInput::Raw(AudioStream {
                input: Box::new(source),
            }),
            None,
        );

        {
            let mut call = call_lock.lock().await;
            let _handle = call.play_only_input(input);
        }

        let mut guard = self
            .inner
            .active_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(tx);
        Ok(())
    }
}

/// Platform-agnostic [`AudioOutputAdapter`] forwarding Opus frames from `AudioDistributor`
/// into the active Discord voice call.
pub struct DiscordAudioAdapter {
    discord: DiscordManager,
}

impl DiscordAudioAdapter {
    #[must_use]
    pub const fn new(discord: DiscordManager) -> Self {
        Self { discord }
    }
}

impl AudioOutputAdapter for DiscordAudioAdapter {
    fn name(&self) -> &'static str {
        "discord"
    }

    fn is_available(&self) -> bool {
        self.discord.has_voice_channel()
    }

    fn send_opus_frame<'a>(
        &'a self,
        frame: Arc<[u8]>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move { self.discord.send_opus_frame(frame).await })
    }
}

struct DiscordGatewayHandler {
    state: AppState,
    manager: DiscordManager,
}

#[async_trait]
impl EventHandler for DiscordGatewayHandler {
    async fn ready(&self, ctx: Context, ready: Ready) {
        tracing::info!(bot = %ready.user.name, "connected to Discord Gateway");
        {
            let mut guard = self
                .manager
                .inner
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.connected = true;
            guard.bot_user_id = Some(ready.user.id.get());
            guard.bot_username = Some(ready.user.name.clone());
            guard.last_error = None;
        }
        self.state.host_admin.teamspeak_panel.start_with_discord(
            &self.state.env,
            Arc::clone(&ctx.http),
            ready.user.id,
        );
        self.manager.broadcast_status(&self.state);
    }

    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        if let Some(gid) = NonZeroU64::new(guild.id.get()) {
            let _ = crate::infrastructure::repositories::discord::record_guild(&self.state.db, gid);
        }
        let mut voice_channels = HashMap::new();
        for (ch_id, ch) in &guild.channels {
            if matches!(
                ch.kind,
                serenity::model::channel::ChannelType::Voice
                    | serenity::model::channel::ChannelType::Stage
            ) {
                voice_channels.insert(ch_id.get(), ch.name.clone());
            }
        }
        let mut user_voice = HashMap::new();
        for (user_id, vs) in &guild.voice_states {
            if let Some(ch_id) = vs.channel_id {
                user_voice.insert(user_id.get(), ch_id.get());
            }
        }
        {
            let mut guard = self
                .manager
                .inner
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.guilds.insert(
                guild.id.get(),
                GuildSnapshot {
                    name: guild.name,
                    voice_channels,
                    user_voice,
                },
            );
        }
        self.manager.broadcast_status(&self.state);
    }

    async fn voice_state_update(&self, _ctx: Context, _old: Option<VoiceState>, new: VoiceState) {
        let Some(guild_id) = new.guild_id else {
            return;
        };
        let mut bot_disconnected = false;
        let mut departed_channel: Option<u64> = None;
        {
            let mut guard = self
                .manager
                .inner
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(snap) = guard.guilds.get_mut(&guild_id.get()) {
                let prev_channel = snap.user_voice.get(&new.user_id.get()).copied();
                if let Some(ch_id) = new.channel_id {
                    snap.user_voice.insert(new.user_id.get(), ch_id.get());
                    if prev_channel.is_some_and(|old| old != ch_id.get()) {
                        departed_channel = prev_channel;
                    }
                } else {
                    snap.user_voice.remove(&new.user_id.get());
                    departed_channel = prev_channel;
                }
            }
            if guard.bot_user_id == Some(new.user_id.get()) {
                if let Some(ch_id) = new.channel_id {
                    guard.active_guild_id = Some(guild_id.get());
                    guard.active_channel_id = Some(ch_id.get());
                } else if guard.active_guild_id == Some(guild_id.get()) {
                    guard.active_guild_id = None;
                    guard.active_channel_id = None;
                    bot_disconnected = true;
                }
            }
        }
        if let Some(old_ch) = departed_channel {
            self.state.discord_video.revoke_participant_sessions(
                new.user_id.get(),
                guild_id.get(),
                old_ch,
            );
        }
        if bot_disconnected {
            self.manager.clear_stream();
        }
        self.manager.broadcast_status(&self.state);
    }

    #[allow(clippy::too_many_lines)]
    async fn message(&self, ctx: Context, msg: Message) {
        if msg.author.bot {
            return;
        }
        if crate::domain::host_admin::discord_commands::try_handle_discord_host_command(
            &ctx,
            &msg,
            &self.state,
        )
        .await
        {
            return;
        }
        let Some(guild_id_raw) = msg.guild_id else {
            return;
        };
        let Some(guild_id) = NonZeroU64::new(guild_id_raw.get()) else {
            return;
        };
        let Some(user_id) = NonZeroU64::new(msg.author.id.get()) else {
            return;
        };

        let prefix = self.state.settings.application().prefix;
        let Some(parsed) = parse_chat_command(&msg.content, &prefix) else {
            return;
        };

        match parsed.command.as_str() {
            "help" => {
                crate::domain::host_admin::discord_commands::send_discord_help_embed(
                    &ctx,
                    &msg,
                    &self.state,
                    &prefix,
                )
                .await;
                return;
            }
            "join" | "entrar" => {
                let (reply, is_err) = match self
                    .manager
                    .user_voice_channel(guild_id.get(), user_id.get())
                {
                    Some(channel_id) => match self
                        .manager
                        .join_channel(&self.state, guild_id, channel_id)
                        .await
                    {
                        Ok(status) => (
                            format!(
                                "Conectado ao canal de voz **{}**.",
                                status.active_channel_name.as_deref().unwrap_or("Discord")
                            ),
                            false,
                        ),
                        Err(err) => (err.to_string(), true),
                    },
                    None => (
                        "Entre em um canal de voz primeiro para eu me conectar a você.".to_owned(),
                        true,
                    ),
                };
                crate::domain::host_admin::discord_commands::reply_command_embed(
                    &ctx,
                    &msg,
                    "Discord — Voz",
                    &reply,
                    is_err,
                )
                .await;
                return;
            }
            "leave" | "sair" => {
                let (reply, is_err) = match self.manager.leave_channel(&self.state).await {
                    Ok(_) => ("Saí do canal de voz do Discord.".to_owned(), false),
                    Err(err) => (err.to_string(), true),
                };
                crate::domain::host_admin::discord_commands::reply_command_embed(
                    &ctx,
                    &msg,
                    "Discord — Voz",
                    &reply,
                    is_err,
                )
                .await;
                return;
            }
            "watch" | "assistir" | "activity" => {
                let (reply, is_err) = match self.state.env.discord_activity.as_ref() {
                    None => (
                        "A Discord Activity de vídeo está desativada. Configure DISCORD_ACTIVITY_ENABLED, DISCORD_ACTIVITY_CLIENT_ID e DISCORD_ACTIVITY_CLIENT_SECRET no servidor.".to_owned(),
                        true,
                    ),
                    Some(activity_cfg) => {
                        let target_channel = self
                            .manager
                            .user_voice_channel(guild_id.get(), user_id.get())
                            .or_else(|| {
                                self.manager
                                    .status()
                                    .active_channel_id
                                    .and_then(|raw| raw.parse::<NonZeroU64>().ok())
                            });
                        match (
                            target_channel,
                            activity_cfg.client_id().parse::<u64>().ok().and_then(NonZeroU64::new),
                        ) {
                            (None, _) => (
                                "Entre em um canal de voz primeiro para abrir a Activity de vídeo.".to_owned(),
                                true,
                            ),
                            (_, None) => (
                                "DISCORD_ACTIVITY_CLIENT_ID inválido no servidor.".to_owned(),
                                true,
                            ),
                            (Some(channel_id), Some(app_id)) => {
                                let invite_builder = serenity::builder::CreateInvite::new()
                                    .max_age(3600)
                                    .max_uses(0)
                                    .target_type(
                                        serenity::model::invite::InviteTargetType::EmbeddedApplication,
                                    )
                                    .target_application_id(serenity::model::id::ApplicationId::new(
                                        app_id.get(),
                                    ));
                                match ChannelId::new(channel_id.get())
                                    .create_invite(&ctx.http, invite_builder)
                                    .await
                                {
                                    Ok(invite) => {
                                        let current_title = self
                                            .state
                                            .discord_video
                                            .active_session()
                                            .map_or_default(|s| {
                                                format!("\nTocando agora: **{}**", s.title)
                                            });
                                        (
                                            format!(
                                                "Clique no link oficial para abrir a Discord Activity neste canal de voz:\nhttps://discord.gg/{}{current_title}",
                                                invite.code
                                            ),
                                            false,
                                        )
                                    }
                                    Err(err) => (
                                        format!(
                                            "Não foi possível criar o convite da Discord Activity (verifique a permissão Criar Convite): {err}"
                                        ),
                                        true,
                                    ),
                                }
                            }
                        }
                    }
                };
                crate::domain::host_admin::discord_commands::reply_command_embed(
                    &ctx,
                    &msg,
                    "Discord — Vídeo (Activity)",
                    &reply,
                    is_err,
                )
                .await;
                return;
            }
            _ => {}
        }

        // Auto-join caller's voice channel only for playback/control commands, not read-only queries.
        let is_read_only_query = matches!(
            parsed.command.as_str(),
            "sons" | "queue" | "nowplaying" | "status"
        );
        if !is_read_only_query
            && !self.manager.has_voice_channel()
            && let Some(channel_id) = self
                .manager
                .user_voice_channel(guild_id.get(), user_id.get())
        {
            let _ = self
                .manager
                .join_channel(&self.state, guild_id, channel_id)
                .await;
        }

        let can_manage = self
            .manager
            .user_voice_channel(guild_id.get(), user_id.get())
            .is_some();

        match crate::domain::chat_handler::handle_discord_chat_message(
            &self.state,
            guild_id,
            user_id,
            &msg.author.name,
            &msg.content,
            can_manage,
        )
        .await
        {
            Ok(Some(reply)) => {
                let title = match parsed.command.as_str() {
                    "sons" => "Soundboard — Sons cadastrados",
                    "queue" => "Fila de reprodução",
                    "nowplaying" => "Tocando agora",
                    _ => "Pentelho Soundbar",
                };
                crate::domain::host_admin::discord_commands::reply_command_embed(
                    &ctx, &msg, title, &reply, false,
                )
                .await;
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "Discord command dispatch failed");
                crate::domain::host_admin::discord_commands::reply_command_embed(
                    &ctx,
                    &msg,
                    "Erro no comando",
                    &format!("Erro ao executar comando: {err}"),
                    true,
                )
                .await;
            }
        }
    }

    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {
        if let Interaction::Component(component) = interaction {
            crate::domain::host_admin::discord_commands::handle_component_interaction(
                &ctx,
                &component,
                &self.state,
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_discord_manager_is_disabled_and_unavailable() {
        let manager = DiscordManager::new();
        let status = manager.status();
        assert!(!status.enabled);
        assert!(!status.connected);
        assert!(status.active_guild_id.is_none());
        assert!(status.active_channel_id.is_none());
        assert!(status.guilds.is_empty());

        let adapter = DiscordAudioAdapter::new(manager);
        assert_eq!(adapter.name(), "discord");
        assert!(!adapter.is_available());
    }
}
