use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::config::env::Environment;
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

#[derive(Debug, Clone)]
struct InnerTs {
    status: BotStatus,
    channels: Vec<TsChannel>,
    users: Vec<TsUser>,
    resolved_address: Option<String>,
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
                channels: Vec::new(),
                users: Vec::new(),
                resolved_address: None,
            })),
            started_at: Instant::now(),
        }
    }

    pub fn uptime_seconds(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64()
    }

    pub fn status(&self) -> BotStatus {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .status
            .clone()
    }

    pub fn channels(&self) -> Vec<TsChannel> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .channels
            .clone()
    }

    pub fn users(&self) -> Vec<TsUser> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .users
            .clone()
    }

    pub fn set_snapshot(&self, channels: Vec<TsChannel>, users: Vec<TsUser>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.channels = channels;
        guard.users = users;
    }

    pub async fn connect(&self, env: &Environment, host: &str, port: u16) -> AppResult<BotStatus> {
        if host.trim().is_empty() {
            return Err(AppError::bad_request("TS_HOST não configurado"));
        }
        let _identity = ensure_bot_identity(&env.storage.identity_dir)?;
        let address = resolve_voice_address(host, port).await?;

        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.resolved_address = Some(address);
        guard.status = BotStatus {
            connected: true,
            channel_id: Some("0".to_owned()),
            error: None,
        };
        Ok(guard.status.clone())
    }

    pub fn disconnect(&self) -> BotStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.status = BotStatus {
            connected: false,
            channel_id: None,
            error: None,
        };
        guard.status.clone()
    }

    pub fn join_channel(&self, channel_id: &str) -> AppResult<BotStatus> {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.status.connected {
            return Err(AppError::conflict("Bot desconectado"));
        }
        guard.status.channel_id = Some(channel_id.to_owned());
        Ok(guard.status.clone())
    }
}

/// Ensures `bot.json` exists inside the identity directory with `0600` permissions on Unix.
pub fn ensure_bot_identity(identity_dir: &Path) -> AppResult<String> {
    std::fs::create_dir_all(identity_dir)?;
    let path = identity_dir.join("bot.json");
    if path.exists() {
        let raw = std::fs::read_to_string(&path)?;
        let parsed: IdentityFile = serde_json::from_str(&raw)?;
        if !parsed.identity.is_empty() {
            return Ok(parsed.identity);
        }
    }

    let generated = format!("10V{}", uuid::Uuid::new_v4().simple());
    let serialized = serde_json::to_string(&IdentityFile {
        identity: generated.clone(),
    })?;
    std::fs::write(&path, serialized)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(generated)
}

pub fn avatar_md5_hex(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    hex::encode(digest)
}
