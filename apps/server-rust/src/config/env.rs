use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::config::constants::{
    SERVER_PORT, STORAGE_DATABASE_DIR, STORAGE_DATABASE_FILE, STORAGE_IDENTITY_DIR,
    STORAGE_SOUNDS_DIR, STORAGE_THUMBNAILS_DIR, STORAGE_VIDEOS_DIR,
};
use crate::config::discord::DiscordActivityConfig;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeEnv {
    Development,
    Test,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryProtocol {
    Ssh,
    Raw,
}

#[derive(Debug, Clone)]
pub struct StoragePaths {
    pub data_root: PathBuf,
    pub database_file: PathBuf,
    pub sounds_dir: PathBuf,
    pub identity_dir: PathBuf,
    pub videos_dir: PathBuf,
    pub thumbnails_dir: PathBuf,
}

impl StoragePaths {
    pub fn from_root(root: PathBuf) -> Self {
        Self {
            database_file: root.join(STORAGE_DATABASE_DIR).join(STORAGE_DATABASE_FILE),
            sounds_dir: root.join(STORAGE_SOUNDS_DIR),
            identity_dir: root.join(STORAGE_IDENTITY_DIR),
            videos_dir: root.join(STORAGE_VIDEOS_DIR),
            thumbnails_dir: root.join(STORAGE_THUMBNAILS_DIR),
            data_root: root,
        }
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        if let Some(parent) = self.database_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::create_dir_all(&self.sounds_dir)?;
        std::fs::create_dir_all(&self.identity_dir)?;
        std::fs::create_dir_all(&self.videos_dir)?;
        std::fs::create_dir_all(&self.thumbnails_dir)?;
        Ok(())
    }
}

/// Environment configuration mirroring `apps/server/src/config/env.ts`.
/// Sensitive fields are intentionally omitted from `Debug` output.
#[derive(Clone)]
pub struct Environment {
    pub node_env: NodeEnv,
    pub log_level: String,
    pub server_port: u16,
    pub web_port: u16,
    pub web_bind_address: String,
    pub ts_host: String,
    pub ts_port: u16,
    pub ts_password: String,
    pub ts_channel_password: String,
    pub ts_query_host: String,
    pub ts_query_port: u16,
    pub ts_query_server_id: u64,
    pub ts_query_protocol: QueryProtocol,
    pub ts_query_user: String,
    pub ts_query_password: String,
    pub ts_query_host_fingerprint: String,
    pub storage: StoragePaths,
    pub admin_username: String,
    pub admin_password: String,
    pub jwt_secret: String,
    pub spotify_client_id: String,
    pub spotify_client_secret: String,
    pub webrtc_stun_url: String,
    pub webrtc_turn_url: String,
    pub webrtc_turn_username: String,
    pub webrtc_turn_password: String,
    pub cookie_secure: bool,
    pub discord_activity: Option<DiscordActivityConfig>,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Environment")
            .field("node_env", &self.node_env)
            .field("log_level", &self.log_level)
            .field("server_port", &self.server_port)
            .field("ts_host", &self.ts_host)
            .field("ts_port", &self.ts_port)
            .field("ts_query_protocol", &self.ts_query_protocol)
            .field("storage", &self.storage)
            .field("admin_username", &self.admin_username)
            .field("cookie_secure", &self.cookie_secure)
            .finish_non_exhaustive()
    }
}

impl Environment {
    pub fn from_process(base_dir: &Path) -> AppResult<Self> {
        let map: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&map, base_dir)
    }

    pub fn from_map(source: &HashMap<String, String>, base_dir: &Path) -> AppResult<Self> {
        let get = |k: &str| source.get(k).cloned().unwrap_or_default();
        let node_env = parse_node_env(source.get("NODE_ENV"))?;
        let log_level = parse_log_level(source.get("LOG_LEVEL"))?;
        let server_port = parse_port(
            source.get("PORT").or_else(|| source.get("SERVER_PORT")),
            SERVER_PORT,
            "PORT",
        )?;
        let web_port = parse_port(source.get("WEB_PORT"), 8080, "WEB_PORT")?;
        let ts_port = parse_port(source.get("TS_PORT"), 9987, "TS_PORT")?;
        let ts_query_protocol = parse_query_protocol(source.get("TS_QUERY_PROTOCOL"))?;
        let default_query_port = if ts_query_protocol == QueryProtocol::Raw {
            10011
        } else {
            10022
        };
        let ts_query_port = parse_port(
            source.get("TS_QUERY_PORT"),
            default_query_port,
            "TS_QUERY_PORT",
        )?;
        let ts_query_server_id =
            parse_positive_u64(source.get("TS_QUERY_SERVER_ID"), 1, "TS_QUERY_SERVER_ID")?;
        let cookie_secure = parse_bool_flag(source.get("COOKIE_SECURE"), "COOKIE_SECURE")?;
        let data_root = resolve_data_root(
            source.get("DATA_PATH").or_else(|| source.get("DATA_DIR")),
            base_dir,
        );

        let admin_username = non_empty(source.get("ADMIN_USERNAME"), "admin");
        let admin_password = get("ADMIN_PASSWORD");
        let jwt_secret = get("JWT_SECRET");
        if node_env == NodeEnv::Production && (admin_password.is_empty() || jwt_secret.is_empty()) {
            return Err(AppError::bad_request(
                "Defina ADMIN_PASSWORD e JWT_SECRET em produção",
            ));
        }

        let ts_host = get("TS_HOST");
        let ts_query_host = non_empty(source.get("TS_QUERY_HOST"), &ts_host);

        Ok(Self {
            node_env,
            log_level,
            server_port,
            web_port,
            web_bind_address: non_empty(source.get("WEB_BIND_ADDRESS"), "127.0.0.1"),
            ts_host,
            ts_port,
            ts_password: get("TS_PASSWORD"),
            ts_channel_password: get("TS_CHANNEL_PASSWORD"),
            ts_query_host,
            ts_query_port,
            ts_query_server_id,
            ts_query_protocol,
            ts_query_user: get("TS_QUERY_USER"),
            ts_query_password: get("TS_QUERY_PASSWORD"),
            ts_query_host_fingerprint: get("TS_QUERY_HOST_FINGERPRINT"),
            storage: StoragePaths::from_root(data_root),
            admin_username,
            admin_password,
            jwt_secret,
            spotify_client_id: get("SPOTIFY_CLIENT_ID"),
            spotify_client_secret: get("SPOTIFY_CLIENT_SECRET"),
            webrtc_stun_url: get("WEBRTC_STUN_URL"),
            webrtc_turn_url: get("WEBRTC_TURN_URL"),
            webrtc_turn_username: get("WEBRTC_TURN_USERNAME"),
            webrtc_turn_password: get("WEBRTC_TURN_PASSWORD"),
            cookie_secure,
            discord_activity: DiscordActivityConfig::from_env(source),
        })
    }
}

fn non_empty(raw: Option<&String>, fallback: &str) -> String {
    raw.filter(|v| !v.is_empty())
        .cloned()
        .unwrap_or_else(|| fallback.to_owned())
}

fn parse_node_env(raw: Option<&String>) -> AppResult<NodeEnv> {
    match raw.map(String::as_str) {
        None | Some("" | "development") => Ok(NodeEnv::Development),
        Some("test") => Ok(NodeEnv::Test),
        Some("production") => Ok(NodeEnv::Production),
        Some(_) => Err(AppError::bad_request("Ambiente inválido: NODE_ENV")),
    }
}

fn parse_log_level(raw: Option<&String>) -> AppResult<String> {
    match raw.map(String::as_str) {
        None | Some("") => Ok("info".to_owned()),
        Some(lvl @ ("fatal" | "error" | "warn" | "info" | "debug" | "trace" | "silent")) => {
            Ok(lvl.to_owned())
        }
        Some(_) => Err(AppError::bad_request("Ambiente inválido: LOG_LEVEL")),
    }
}

fn parse_query_protocol(raw: Option<&String>) -> AppResult<QueryProtocol> {
    match raw.map(String::as_str) {
        None | Some("" | "ssh") => Ok(QueryProtocol::Ssh),
        Some("raw") => Ok(QueryProtocol::Raw),
        Some(_) => Err(AppError::bad_request(
            "Ambiente inválido: TS_QUERY_PROTOCOL",
        )),
    }
}

fn parse_bool_flag(raw: Option<&String>, name: &str) -> AppResult<bool> {
    match raw.map(String::as_str) {
        None | Some("" | "false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(AppError::bad_request(format!("Ambiente inválido: {name}"))),
    }
}

fn parse_positive_u64(raw: Option<&String>, default: u64, name: &str) -> AppResult<u64> {
    match raw.map(String::as_str) {
        None | Some("") => Ok(default),
        Some(value) => value
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| AppError::bad_request(format!("Ambiente inválido: {name}"))),
    }
}

fn resolve_data_root(raw: Option<&String>, base_dir: &Path) -> PathBuf {
    let value = raw
        .filter(|v| !v.is_empty())
        .map_or("./data", String::as_str);
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base_dir.join(path)
    }
}

fn parse_port(raw: Option<&String>, default: u16, name: &str) -> AppResult<u16> {
    match raw.map(String::as_str) {
        None | Some("") => Ok(default),
        Some(value) => value
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1)
            .ok_or_else(|| AppError::bad_request(format!("Ambiente inválido: {name}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_secrets_in_production() {
        let mut map = HashMap::new();
        map.insert("NODE_ENV".to_owned(), "production".to_owned());
        assert!(Environment::from_map(&map, Path::new("/tmp")).is_err());

        map.insert("ADMIN_PASSWORD".to_owned(), "supersecret".to_owned());
        map.insert("JWT_SECRET".to_owned(), "jwtsecret".to_owned());
        let env = Environment::from_map(&map, Path::new("/tmp")).expect("valid prod env");
        assert_eq!(env.node_env, NodeEnv::Production);
        let debug = format!("{env:?}");
        assert!(!debug.contains("supersecret"));
        assert!(!debug.contains("jwtsecret"));
    }

    #[test]
    fn raw_query_protocol_defaults_port_to_10011() {
        let mut map = HashMap::new();
        map.insert("TS_QUERY_PROTOCOL".to_owned(), "raw".to_owned());
        let env = Environment::from_map(&map, Path::new("/tmp")).expect("valid env");
        assert_eq!(env.ts_query_port, 10011);
    }
}
