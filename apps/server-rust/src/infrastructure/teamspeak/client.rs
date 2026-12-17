use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use utoipa::ToSchema;

use crate::config::env::Environment;
use crate::domain::voice::ports::RawTeamspeakVoicePacket;
use crate::infrastructure::teamspeak::escape::escape_ts;
use crate::infrastructure::teamspeak::protocol::connection::{
    TsConnectOptions, TsConnectionHandle, TsLiveEvent, connect_teamspeak_with_events_and_voice,
};
use crate::infrastructure::teamspeak::protocol::identity::TsIdentity;
use crate::infrastructure::teamspeak::voice_address::resolve_voice_address;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BotStatus {
    pub connected: bool,
    pub channel_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TsChannel {
    pub id: String,
    pub name: String,
    pub parent_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TsUser {
    pub id: u64,
    pub uid: String,
    pub name: String,
    pub channel_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IdentityFile {
    identity: String,
}

pub type OutboundOpusTap = Arc<dyn Fn(&[u8]) + Send + Sync>;

struct InnerTs {
    status: BotStatus,
    handle: Option<TsConnectionHandle>,
    client_id: u16,
    events_tx: Option<mpsc::UnboundedSender<TsLiveEvent>>,
    voice_tx: Option<mpsc::Sender<RawTeamspeakVoicePacket>>,
    outbound_opus_tap: Option<OutboundOpusTap>,
}

#[derive(Clone)]
pub struct TeamSpeakManager {
    inner: Arc<RwLock<InnerTs>>,
    started_at: Instant,
}

impl Default for TeamSpeakManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamSpeakManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(InnerTs {
                status: BotStatus {
                    connected: false,
                    channel_id: None,
                    error: None,
                },
                handle: None,
                client_id: 0,
                events_tx: None,
                voice_tx: None,
                outbound_opus_tap: None,
            })),
            started_at: Instant::now(),
        }
    }

    pub fn set_event_sender(&self, tx: mpsc::UnboundedSender<TsLiveEvent>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.events_tx = Some(tx);
    }

    pub fn set_voice_sender(&self, tx: mpsc::Sender<RawTeamspeakVoicePacket>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.voice_tx = Some(tx);
    }

    /// Registers a non-blocking observer invoked for every outbound Opus frame sent to `TeamSpeak`.
    pub fn set_outbound_opus_tap(&self, tap: OutboundOpusTap) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.outbound_opus_tap = Some(tap);
    }

    pub fn own_uid(&self) -> Option<String> {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.handle.as_ref().and_then(TsConnectionHandle::own_uid)
    }

    pub fn client_id(&self) -> u16 {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .client_id
    }

    pub async fn exec_raw_command(&self, cmd: String) -> AppResult<()> {
        let handle = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?
        };
        handle.exec_command(cmd).await
    }

    pub async fn exec_command_rows(
        &self,
        cmd: String,
    ) -> AppResult<Vec<std::collections::HashMap<String, String>>> {
        let handle = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?
        };
        handle.exec_command_rows(cmd).await
    }

    pub async fn init_file_upload(
        &self,
        cmd: String,
    ) -> AppResult<std::collections::HashMap<String, String>> {
        let handle = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?
        };
        handle.init_file_upload(cmd).await
    }

    pub fn server_info(&self) -> Option<(String, Option<String>, Vec<String>)> {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.handle.as_ref().map(TsConnectionHandle::server_info)
    }

    pub fn mark_disconnected(&self, error: Option<String>) -> BotStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.handle = None;
        guard.client_id = 0;
        guard.status = BotStatus {
            connected: false,
            channel_id: None,
            error,
        };
        guard.status.clone()
    }

    pub fn uptime_seconds(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64()
    }

    pub fn status(&self) -> BotStatus {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut status = guard.status.clone();
        if let Some(ref handle) = guard.handle {
            let (_, _, _, live_cid) = handle.snapshot();
            if live_cid.is_some() {
                status.channel_id = live_cid;
            }
        }
        status
    }

    pub fn channels(&self) -> Vec<TsChannel> {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .handle
            .as_ref()
            .map_or_else(Vec::new, |h| h.snapshot().0)
    }

    pub fn users(&self) -> Vec<TsUser> {
        let guard = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .handle
            .as_ref()
            .map_or_else(Vec::new, |h| h.snapshot().1)
    }

    pub async fn connect(
        &self,
        env: &Environment,
        host: &str,
        port: u16,
        nickname: &str,
        default_channel: &str,
    ) -> AppResult<BotStatus> {
        if host.trim().is_empty() {
            return Err(AppError::bad_request("TS_HOST não configurado"));
        }
        if self.status().connected {
            return Ok(self.status());
        }

        let identity = ensure_bot_identity(&env.storage.identity_dir)?;
        let resolved_str = resolve_voice_address(host, port).await?;
        let address: SocketAddr = resolved_str
            .parse()
            .map_err(|_| AppError::bad_request("Endereço TeamSpeak inválido"))?;

        let opts = TsConnectOptions {
            address,
            nickname: nickname.to_owned(),
            server_password: env.ts_password.clone(),
            default_channel: default_channel.to_owned(),
            default_channel_password: env.ts_channel_password.clone(),
        };

        let (events_tx, voice_tx) = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (guard.events_tx.clone(), guard.voice_tx.clone())
        };

        tracing::info!(%address, nickname, "connecting to TeamSpeak server");
        match connect_teamspeak_with_events_and_voice(identity, opts, events_tx, voice_tx).await {
            Ok((handle, clid)) => {
                let (_, _, _, channel_id) = handle.snapshot();
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.handle = Some(handle);
                guard.client_id = clid;
                let status = BotStatus {
                    connected: true,
                    channel_id: channel_id.or_else(|| Some("0".to_owned())),
                    error: None,
                };
                guard.status = status.clone();
                drop(guard);

                // Publish the active bot avatar in the background (matching Node.js setBotAvatar).
                let ts_bg = self.clone();
                let data_dir = env.storage.data_root.clone();
                tokio::spawn(async move {
                    // Brief pause so initial notifycliententerview populates own_uid for TS6 S3.
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    if let Err(err) = crate::infrastructure::teamspeak::avatar::upload_bot_avatar(
                        &ts_bg, &data_dir,
                    )
                    .await
                    {
                        tracing::warn!(error = %err, "failed to publish TeamSpeak bot avatar");
                    }
                });

                Ok(status)
            }
            Err(err) => {
                let mut guard = self
                    .inner
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.handle = None;
                guard.client_id = 0;
                guard.status = BotStatus {
                    connected: false,
                    channel_id: None,
                    error: Some(err.to_string()),
                };
                Err(err)
            }
        }
    }

    pub async fn disconnect(&self) -> BotStatus {
        let existing = {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.client_id = 0;
            guard.status = BotStatus {
                connected: false,
                channel_id: None,
                error: None,
            };
            guard.handle.take()
        };
        if let Some(handle) = existing {
            handle.disconnect().await;
        }
        self.status()
    }

    pub async fn join_channel(&self, channel_id: &str) -> AppResult<BotStatus> {
        let (handle, clid) = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let handle = guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?;
            (handle, guard.client_id)
        };
        handle
            .exec_command(format!("clientmove clid={clid} cid={channel_id}"))
            .await?;
        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.status.channel_id = Some(channel_id.to_owned());
        }
        Ok(self.status())
    }

    pub async fn send_voice_opus(&self, frame: Vec<u8>) -> AppResult<()> {
        let (handle, tap) = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let handle = guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?;
            (handle, guard.outbound_opus_tap.clone())
        };
        if let Some(tap) = tap {
            tap(&frame);
        }
        handle.send_voice(frame, 5).await
    }

    /// Sends a text message to the current channel (`target_mode == 2`) or a private user (`target_mode == 1`),
    /// splitting into 900-character chunks to stay within `TeamSpeak`'s 1024-byte text limit.
    pub async fn reply_text(&self, target_mode: u8, invoker_id: u64, text: &str) -> AppResult<()> {
        let (handle, channel_id) = {
            let guard = self
                .inner
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let handle = guard
                .handle
                .clone()
                .ok_or_else(|| AppError::conflict("Bot desconectado"))?;
            let cid = handle
                .snapshot()
                .3
                .or_else(|| guard.status.channel_id.clone())
                .unwrap_or_else(|| "0".to_owned());
            (handle, cid)
        };

        let target = if target_mode == 2 {
            channel_id
        } else {
            invoker_id.to_string()
        };

        for chunk in split_text_chunks(text, 900) {
            let cmd = format!(
                "sendtextmessage targetmode={target_mode} target={target} msg={}",
                escape_ts(&chunk)
            );
            handle.exec_command(cmd).await?;
        }
        Ok(())
    }
}

fn split_text_chunks(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;
    for ch in text.chars() {
        if count >= max_chars {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
        current.push(ch);
        count += 1;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Ensures `bot.json` exists inside the identity directory with `0600` permissions and security level >= 10.
pub fn ensure_bot_identity(identity_dir: &Path) -> AppResult<TsIdentity> {
    std::fs::create_dir_all(identity_dir)?;
    let path = identity_dir.join("bot.json");
    let mut identity = if path.exists() {
        let raw = std::fs::read_to_string(&path)?;
        serde_json::from_str::<IdentityFile>(&raw)
            .ok()
            .and_then(|f| TsIdentity::parse(&f.identity).ok())
            .unwrap_or_else(|| TsIdentity::generate(10))
    } else {
        TsIdentity::generate(10)
    };

    if identity.security_level() < 10 {
        identity.upgrade_to_level(10);
    }

    let serialized = serde_json::to_string(&IdentityFile {
        identity: identity.export(),
    })?;
    std::fs::write(&path, serialized)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(identity)
}

pub fn avatar_md5_hex(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    hex::encode(digest)
}
