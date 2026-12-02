use std::sync::{Arc, RwLock};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::config::constants::{
    VIDEO_AUDIO_BITRATE_KBPS, VIDEO_BUFFER_SECONDS, VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS,
    VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH, VIDEO_MAX_UPLOAD_SIZE_MB,
    VIDEO_SEARCH_TIMEOUT_SECONDS, VIDEO_STREAM_TIMEOUT_SECONDS,
};
use crate::config::settings::{ApplicationSettings, AutoChannelSettings};
use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub struct OperationalSettings {
    pub global_cooldown_seconds: u32,
    pub max_upload_size_mb: u32,
    pub max_audio_duration_seconds: u32,
    pub music_search_timeout_seconds: u32,
    pub music_stream_timeout_seconds: u32,
    pub video_max_upload_size_mb: u32,
    pub video_default_width: u32,
    pub video_default_height: u32,
    pub video_default_fps: u32,
    pub video_default_bitrate_kbps: u32,
    pub video_audio_bitrate_kbps: u32,
    pub video_buffer_seconds: u32,
    pub video_search_timeout_seconds: u32,
    pub video_stream_timeout_seconds: u32,
}

impl Default for OperationalSettings {
    fn default() -> Self {
        Self {
            global_cooldown_seconds: 0,
            max_upload_size_mb: 10,
            max_audio_duration_seconds: 300,
            music_search_timeout_seconds: 15,
            music_stream_timeout_seconds: 20,
            video_max_upload_size_mb: VIDEO_MAX_UPLOAD_SIZE_MB,
            video_default_width: VIDEO_DEFAULT_WIDTH,
            video_default_height: VIDEO_DEFAULT_HEIGHT,
            video_default_fps: VIDEO_DEFAULT_FPS,
            video_default_bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
            video_audio_bitrate_kbps: VIDEO_AUDIO_BITRATE_KBPS,
            video_buffer_seconds: VIDEO_BUFFER_SECONDS,
            video_search_timeout_seconds: VIDEO_SEARCH_TIMEOUT_SECONDS,
            video_stream_timeout_seconds: VIDEO_STREAM_TIMEOUT_SECONDS,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ConnectionOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct SettingsRepository {
    db: Database,
}

impl SettingsRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn get(&self, key: &str) -> AppResult<Option<String>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
        })
    }

    pub fn insert_if_absent<T: Serialize>(&self, key: &str, value: &T) -> AppResult<()> {
        let serialized = serde_json::to_string(value)?;
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
                params![key, serialized],
            )?;
            Ok(())
        })
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> AppResult<()> {
        let serialized = serde_json::to_string(value)?;
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
                params![key, serialized],
            )?;
            Ok(())
        })
    }
}

#[derive(Debug, Clone)]
struct SettingsCache {
    application: ApplicationSettings,
    auto_channel: AutoChannelSettings,
    operational: OperationalSettings,
    connection: ConnectionOverrides,
}

#[derive(Clone)]
pub struct SettingsService {
    repo: SettingsRepository,
    cache: Arc<RwLock<SettingsCache>>,
}

impl SettingsService {
    pub fn initialize(db: Database) -> AppResult<Self> {
        let repo = SettingsRepository::new(db);
        let application = load_application_settings(&repo)?;
        let auto_channel = load_auto_channel_settings(&repo)?;
        let operational = load_operational_settings(&repo)?;
        let connection = load_connection_overrides(&repo)?;
        repo.insert_if_absent("configuration.version", &1_u32)?;

        Ok(Self {
            repo,
            cache: Arc::new(RwLock::new(SettingsCache {
                application,
                auto_channel,
                operational,
                connection,
            })),
        })
    }

    pub fn application(&self) -> ApplicationSettings {
        self.cache
            .read()
            .expect("settings cache poisoned")
            .application
            .clone()
    }

    pub fn auto_channel(&self) -> AutoChannelSettings {
        self.cache
            .read()
            .expect("settings cache poisoned")
            .auto_channel
            .clone()
    }

    pub fn operational(&self) -> OperationalSettings {
        self.cache
            .read()
            .expect("settings cache poisoned")
            .operational
            .clone()
    }

    pub fn connection(&self) -> ConnectionOverrides {
        self.cache
            .read()
            .expect("settings cache poisoned")
            .connection
            .clone()
    }

    pub fn update_application(&self, next: ApplicationSettings) -> AppResult<ApplicationSettings> {
        validate_application(&next)?;
        let map = serde_json::to_value(&next)?;
        if let Some(obj) = map.as_object() {
            for (k, v) in obj {
                self.repo.set(&format!("app.{k}"), v)?;
            }
        }
        let mut guard = self.cache.write().expect("settings cache poisoned");
        guard.application = next.clone();
        Ok(next)
    }

    pub fn update_auto_channel(&self, next: AutoChannelSettings) -> AppResult<AutoChannelSettings> {
        validate_auto_channel(&next)?;
        self.repo.set("auto_channel", &next)?;
        let mut guard = self.cache.write().expect("settings cache poisoned");
        guard.auto_channel = next.clone();
        Ok(next)
    }

    pub fn update_operational(
        &self,
        max_upload_mb: Option<u32>,
        max_duration_seconds: Option<u32>,
    ) -> AppResult<OperationalSettings> {
        let mut next = self.operational();
        if let Some(mb) = max_upload_mb {
            if !(1..=2048).contains(&mb) {
                return Err(AppError::bad_request(
                    "maxUploadMb deve estar entre 1 e 2048",
                ));
            }
            next.max_upload_size_mb = mb;
        }
        if let Some(secs) = max_duration_seconds {
            if !(1..=86400).contains(&secs) {
                return Err(AppError::bad_request(
                    "maxDurationSeconds deve estar entre 1 e 86400",
                ));
            }
            next.max_audio_duration_seconds = secs;
        }
        self.repo.set("configuration.operational", &next)?;
        let mut guard = self.cache.write().expect("settings cache poisoned");
        guard.operational = next.clone();
        Ok(next)
    }

    pub fn update_connection(
        &self,
        host: Option<String>,
        port: Option<u16>,
    ) -> AppResult<ConnectionOverrides> {
        let mut next = self.connection();
        if let Some(h) = host {
            let trimmed = h.trim().to_owned();
            if trimmed.len() > 255
                || trimmed.contains("://")
                || trimmed.chars().any(|c| c.is_whitespace() || c == '/')
            {
                return Err(AppError::bad_request(
                    "Host deve conter apenas domínio ou IP",
                ));
            }
            next.host = Some(trimmed);
        }
        if let Some(p) = port {
            if p == 0 {
                return Err(AppError::bad_request("Porta deve estar entre 1 e 65535"));
            }
            next.port = Some(p);
        }
        self.repo.set("configuration.connection", &next)?;
        let mut guard = self.cache.write().expect("settings cache poisoned");
        guard.connection = next.clone();
        Ok(next)
    }
}

fn load_application_settings(repo: &SettingsRepository) -> AppResult<ApplicationSettings> {
    let defaults = ApplicationSettings::default();
    let mut map = serde_json::to_value(&defaults)?
        .as_object()
        .cloned()
        .unwrap_or_default();

    for (key, default_val) in map.clone() {
        let storage_key = format!("app.{key}");
        if let Some(raw) = repo.get(&storage_key)? {
            let parsed: serde_json::Value = serde_json::from_str(&raw)?;
            map.insert(key, parsed);
        } else if key == "musicVolume" {
            if let Some(old_vol) = repo.get("music_volume")?
                && let Ok(parsed) = old_vol.parse::<u8>()
            {
                map.insert(key, serde_json::Value::from(parsed));
                continue;
            }
            repo.insert_if_absent(&storage_key, &default_val)?;
        } else {
            repo.insert_if_absent(&storage_key, &default_val)?;
        }
    }

    let settings: ApplicationSettings = serde_json::from_value(serde_json::Value::Object(map))?;
    validate_application(&settings)?;
    Ok(settings)
}

fn load_auto_channel_settings(repo: &SettingsRepository) -> AppResult<AutoChannelSettings> {
    let channel = if let Some(raw) = repo.get("auto_channel")? {
        serde_json::from_str::<AutoChannelSettings>(&raw)?
    } else {
        AutoChannelSettings::default()
    };
    validate_auto_channel(&channel)?;
    repo.insert_if_absent("auto_channel", &channel)?;
    repo.insert_if_absent("configuration.autoDefaults", &channel)?;
    Ok(channel)
}

fn load_operational_settings(repo: &SettingsRepository) -> AppResult<OperationalSettings> {
    let op = if let Some(raw) = repo.get("configuration.operational")? {
        serde_json::from_str::<OperationalSettings>(&raw)?
    } else {
        OperationalSettings::default()
    };
    repo.insert_if_absent("configuration.operational", &op)?;
    Ok(op)
}

fn load_connection_overrides(repo: &SettingsRepository) -> AppResult<ConnectionOverrides> {
    if let Some(raw) = repo.get("configuration.connection")? {
        Ok(serde_json::from_str(&raw)?)
    } else {
        Ok(ConnectionOverrides::default())
    }
}

pub fn validate_application(settings: &ApplicationSettings) -> AppResult<()> {
    if settings.volume > 100 || settings.music_volume > 100 {
        return Err(AppError::bad_request("Volume deve estar entre 0 e 100"));
    }
    if settings.bot_name.trim().is_empty() || settings.bot_name.len() > 100 {
        return Err(AppError::bad_request(
            "botName deve ter entre 1 e 100 caracteres",
        ));
    }
    if settings.prefix.trim().is_empty() || settings.prefix.len() > 32 {
        return Err(AppError::bad_request(
            "prefix deve ter entre 1 e 32 caracteres",
        ));
    }
    if settings.video_max_storage_size_gb == 0 || settings.video_max_storage_size_gb > 10_000 {
        return Err(AppError::bad_request("videoMaxStorageSizeGb inválido"));
    }
    Ok(())
}

pub fn validate_auto_channel(settings: &AutoChannelSettings) -> AppResult<()> {
    if settings.poll_interval_seconds == 0 || settings.poll_interval_seconds > 3600 {
        return Err(AppError::bad_request(
            "pollIntervalSeconds deve estar entre 1 e 3600",
        ));
    }
    if settings.idle_timeout_seconds > 86_400 || settings.join_delay_seconds > 3600 {
        return Err(AppError::bad_request(
            "Parâmetros de tempo de auto-channel fora do limite",
        ));
    }
    Ok(())
}
