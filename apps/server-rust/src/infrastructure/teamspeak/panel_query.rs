//! Persistent SSH `ServerQuery` event subscriber (`russh`) for the live `TeamSpeak`
//! presence state and Discord single-message panel.
//!
//! Security & protocol invariants:
//! - Mandatory SHA256 host key fingerprint (`TS_QUERY_HOST_FINGERPRINT`); refuses to
//!   connect if empty or mismatched.
//! - Read-only command allowlist (`use sid=...`, `servernotifyregister`, `channellist`,
//!   `clientlist -away -voice`).
//! - Silent initial snapshot: events before the `clientlist` boundary are ignored.
//! - Excludes `ServerQuery` clients (`client_type != "0"`).
//! - Refreshes mute/away status every 15 seconds via `clientlist -away -voice`.
//! - 60-second whitespace keepalive + exponential backoff reconnect (2s -> 60s).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use russh::client;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::infrastructure::teamspeak::escape::parse_query_rows;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(12);
const STATUS_POLL_INTERVAL: Duration = Duration::from_secs(15);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(60);
const MAX_LINE_BUFFER_BYTES: usize = 2 * 1024 * 1024;
const MAX_ROWS_PER_COMMAND: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelVoiceClient {
    pub id: String,
    pub nickname: String,
    pub channel_id: String,
    pub input_muted: bool,
    pub output_muted: bool,
    pub away: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelVoiceChannel {
    pub id: String,
    pub parent_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamSpeakPresenceSnapshot {
    pub channels: Vec<PanelVoiceChannel>,
    pub clients: Vec<PanelVoiceClient>,
}

#[derive(Debug, Clone)]
pub struct PanelSshConfig {
    pub host: String,
    pub port: u16,
    pub server_id: u64,
    pub username: String,
    pub password: String,
    pub fingerprint: String,
}

impl PanelSshConfig {
    /// Validates mandatory SSH fingerprint (`SHA256:<43 base64 chars>`) and credentials.
    pub fn validate(&self) -> Result<(), String> {
        if self.host.trim().is_empty()
            || self.username.trim().is_empty()
            || self.password.is_empty()
            || self.port == 0
            || self.server_id == 0
            || !is_valid_ssh_fingerprint(&self.fingerprint)
        {
            return Err(
                "Configuração SSH ServerQuery inválida para o painel TeamSpeak: verifique TS_QUERY_HOST, TS_QUERY_USER, TS_QUERY_PASSWORD e TS_QUERY_HOST_FINGERPRINT (SHA256:...).".to_owned(),
            );
        }
        Ok(())
    }
}

/// Validates a pinned SSH SHA256 fingerprint (`SHA256:` followed by 43 Base64 chars, optional `=`).
#[must_use]
pub fn is_valid_ssh_fingerprint(fp: &str) -> bool {
    let trimmed = fp.trim();
    let Some(rest) = trimmed.strip_prefix("SHA256:") else {
        return false;
    };
    let core = rest.strip_suffix('=').unwrap_or(rest);
    core.len() == 43
        && core
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// In-memory presence state machine tracking channels and voice-only clients (`client_type == "0"`).
#[derive(Debug, Default)]
pub struct PresenceState {
    pub channels: Vec<PanelVoiceChannel>,
    pub clients: HashMap<String, PanelVoiceClient>,
}

impl PresenceState {
    pub fn seed(
        &mut self,
        channel_rows: &[HashMap<String, String>],
        client_rows: &[HashMap<String, String>],
    ) {
        self.channels.clear();
        self.clients.clear();
        for row in channel_rows {
            if let Some(id) = row.get("cid").filter(|s| !s.is_empty()) {
                self.channels.push(PanelVoiceChannel {
                    id: id.clone(),
                    parent_id: row
                        .get("pid")
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "0".to_owned()),
                    name: row
                        .get("channel_name")
                        .cloned()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("Canal {id}")),
                });
            }
        }
        for client in parse_voice_clients(client_rows) {
            self.clients.insert(client.id.clone(), client);
        }
    }

    /// Updates mute/away flags from a periodic `clientlist -away -voice` poll.
    /// Returns `true` only if any visible status actually changed.
    pub fn refresh_statuses(&mut self, rows: &[HashMap<String, String>]) -> bool {
        let mut changed = false;
        for client in parse_voice_clients(rows) {
            if let Some(existing) = self.clients.get_mut(&client.id)
                && (existing.input_muted != client.input_muted
                    || existing.output_muted != client.output_muted
                    || existing.away != client.away)
            {
                existing.input_muted = client.input_muted;
                existing.output_muted = client.output_muted;
                existing.away = client.away;
                changed = true;
            }
        }
        changed
    }

    /// Applies a `ServerQuery` `notify*` event. Returns `true` only when visible panel state changes.
    #[allow(clippy::too_many_lines)]
    pub fn apply_event(&mut self, name: &str, row: &HashMap<String, String>) -> bool {
        match name {
            "channelcreated" | "channeledited" | "channelmoved" => {
                let Some(id) = row.get("cid").filter(|s| !s.is_empty()) else {
                    return false;
                };
                if let Some(existing) = self.channels.iter_mut().find(|c| c.id == *id) {
                    let new_name = row
                        .get("channel_name")
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| existing.name.clone());
                    let new_parent = row
                        .get("cpid")
                        .or_else(|| row.get("pid"))
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| existing.parent_id.clone());
                    let changed = existing.name != new_name || existing.parent_id != new_parent;
                    existing.name = new_name;
                    existing.parent_id = new_parent;
                    changed
                } else {
                    self.channels.push(PanelVoiceChannel {
                        id: id.clone(),
                        parent_id: row
                            .get("cpid")
                            .or_else(|| row.get("pid"))
                            .cloned()
                            .unwrap_or_else(|| "0".to_owned()),
                        name: row
                            .get("channel_name")
                            .cloned()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("Canal {id}")),
                    });
                    true
                }
            }
            "channeldeleted" => {
                let Some(id) = row.get("cid").filter(|s| !s.is_empty()) else {
                    return false;
                };
                let before = self.channels.len();
                self.channels.retain(|c| c.id != *id);
                self.channels.len() != before
            }
            "cliententerview" => {
                if row.get("client_type").map(String::as_str) != Some("0") {
                    return false;
                }
                let Some(id) = row.get("clid").filter(|s| !s.is_empty()) else {
                    return false;
                };
                let prev = self.clients.get(id).cloned();
                let client = PanelVoiceClient {
                    id: id.clone(),
                    nickname: row
                        .get("client_nickname")
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .or_else(|| prev.as_ref().map(|p| p.nickname.clone()))
                        .unwrap_or_else(|| "Sem nome".to_owned()),
                    channel_id: row
                        .get("ctid")
                        .or_else(|| row.get("cid"))
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| "0".to_owned()),
                    input_muted: row.get("client_input_muted").map_or_else(
                        || prev.as_ref().is_some_and(|p| p.input_muted),
                        |v| v == "1",
                    ),
                    output_muted: row.get("client_output_muted").map_or_else(
                        || prev.as_ref().is_some_and(|p| p.output_muted),
                        |v| v == "1",
                    ),
                    away: row
                        .get("client_away")
                        .map_or_else(|| prev.as_ref().is_some_and(|p| p.away), |v| v == "1"),
                };
                let changed = prev.as_ref().is_none_or(|p| {
                    p.channel_id != client.channel_id || p.nickname != client.nickname
                });
                self.clients.insert(id.clone(), client);
                changed
            }
            "clientleftview" => {
                let Some(id) = row.get("clid").filter(|s| !s.is_empty()) else {
                    return false;
                };
                if !self.clients.contains_key(id) {
                    return false;
                }
                if let Some(ctid) = row.get("ctid").filter(|s| !s.is_empty() && *s != "0") {
                    if let Some(existing) = self.clients.get_mut(id)
                        && existing.channel_id != *ctid
                    {
                        existing.channel_id.clone_from(ctid);
                        return true;
                    }
                    return false;
                }
                self.clients.remove(id).is_some()
            }
            "clientmoved" => {
                let (Some(id), Some(ctid)) = (
                    row.get("clid").filter(|s| !s.is_empty()),
                    row.get("ctid").filter(|s| !s.is_empty()),
                ) else {
                    return false;
                };
                if let Some(existing) = self.clients.get_mut(id)
                    && existing.channel_id != *ctid
                {
                    existing.channel_id.clone_from(ctid);
                    return true;
                }
                false
            }
            "clientupdated" => {
                let (Some(id), Some(nick)) = (
                    row.get("clid").filter(|s| !s.is_empty()),
                    row.get("client_nickname").filter(|s| !s.is_empty()),
                ) else {
                    return false;
                };
                if let Some(existing) = self.clients.get_mut(id)
                    && existing.nickname != *nick
                {
                    existing.nickname.clone_from(nick);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> TeamSpeakPresenceSnapshot {
        let mut clients: Vec<PanelVoiceClient> = self.clients.values().cloned().collect();
        clients.sort_by_key(|a| a.nickname.to_lowercase());
        TeamSpeakPresenceSnapshot {
            channels: self.channels.clone(),
            clients,
        }
    }
}

fn parse_voice_clients(rows: &[HashMap<String, String>]) -> Vec<PanelVoiceClient> {
    let mut out = Vec::new();
    for row in rows {
        if row.get("client_type").map(String::as_str) != Some("0") {
            continue;
        }
        let (Some(id), Some(channel_id)) = (
            row.get("clid").filter(|s| !s.is_empty()),
            row.get("cid").filter(|s| !s.is_empty()),
        ) else {
            continue;
        };
        out.push(PanelVoiceClient {
            id: id.clone(),
            nickname: row
                .get("client_nickname")
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| "Sem nome".to_owned()),
            channel_id: channel_id.clone(),
            input_muted: row.get("client_input_muted").map(String::as_str) == Some("1"),
            output_muted: row.get("client_output_muted").map(String::as_str) == Some("1"),
            away: row.get("client_away").map(String::as_str) == Some("1"),
        });
    }
    out
}

/// Strict SSH host key handler: ALWAYS verifies the pinned SHA256 fingerprint.
struct PinnedSshHandler {
    expected_fingerprint: String,
}

impl client::Handler for PinnedSshHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        if !is_valid_ssh_fingerprint(&self.expected_fingerprint) {
            return std::future::ready(Ok(false));
        }
        let bytes_res = match server_public_key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key.to_bytes(),
            russh::keys::PublicKeyOrCertificate::Certificate(cert) => cert.to_bytes(),
        };
        let Ok(bytes) = bytes_res else {
            return std::future::ready(Ok(false));
        };
        let digest = Sha256::digest(&bytes);
        let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest);
        let actual = format!("SHA256:{b64}");
        let expected = self.expected_fingerprint.trim().trim_end_matches('=');
        std::future::ready(Ok(actual == expected))
    }
}

/// Runs a persistent SSH `ServerQuery` loop with exponential backoff until `shutdown_rx` signals `true`.
/// Publishes `Some(snapshot)` when connected/updated and `None` while disconnected/reconnecting.
pub async fn run_persistent_ssh_presence_loop(
    config: PanelSshConfig,
    snapshot_tx: watch::Sender<Option<TeamSpeakPresenceSnapshot>>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    if let Err(err) = config.validate() {
        tracing::error!(error = %err, "[TEAMSPEAK PANEL] SSH ServerQuery config invalid; loop stopped");
        return;
    }

    let mut attempt = 0u32;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        match run_single_session(&config, &snapshot_tx, &mut shutdown_rx).await {
            Ok(()) => {
                if *shutdown_rx.borrow() {
                    break;
                }
                attempt = 0;
            }
            Err(err) => {
                tracing::warn!(error = %err, "[TEAMSPEAK PANEL] SSH ServerQuery session ended");
            }
        }
        let _ = snapshot_tx.send(None);
        if *shutdown_rx.borrow() {
            break;
        }
        let exp = 2u64.saturating_pow(attempt.min(5));
        let base_ms = (2_000u64.saturating_mul(exp)).min(60_000);
        let jitter_ms = u64::from(rand::random::<u16>() % 1000);
        let delay = Duration::from_millis(base_ms + jitter_ms);
        attempt = attempt.saturating_add(1);
        tracing::info!(
            retry_in_secs = delay.as_secs(),
            "[TEAMSPEAK PANEL] scheduling SSH ServerQuery reconnect"
        );
        tokio::select! {
            () = tokio::time::sleep(delay) => {}
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
async fn run_single_session(
    config: &PanelSshConfig,
    snapshot_tx: &watch::Sender<Option<TeamSpeakPresenceSnapshot>>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let ssh_config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        ..Default::default()
    });
    let handler = PinnedSshHandler {
        expected_fingerprint: config.fingerprint.clone(),
    };
    let mut handle = tokio::time::timeout(
        CONNECT_TIMEOUT,
        client::connect(ssh_config, (config.host.as_str(), config.port), handler),
    )
    .await
    .map_err(|_| "Timeout ao abrir sessão SSH ServerQuery.".to_owned())?
    .map_err(|_| {
        "Falha na sessão SSH ServerQuery; confira acesso, credenciais e fingerprint.".to_owned()
    })?;

    let auth = handle
        .authenticate_password(&config.username, &config.password)
        .await
        .map_err(|_| "Falha de autenticação SSH ServerQuery.".to_owned())?;
    if !auth.success() {
        return Err("Credenciais SSH ServerQuery recusadas.".to_owned());
    }

    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|_| "Falha ao abrir canal SSH ServerQuery.".to_owned())?;
    channel
        .request_shell(false)
        .await
        .map_err(|_| "Falha ao abrir shell SSH ServerQuery.".to_owned())?;

    let mut read_buf = String::new();
    drain_banner(&mut channel, &mut read_buf).await?;

    let mut state = PresenceState::default();
    let mut ignored_events = Vec::new();
    let _ = ssh_command(
        &mut channel,
        &mut read_buf,
        &format!("use sid={}", config.server_id),
        &mut ignored_events,
    )
    .await?;
    let _ = ssh_command(
        &mut channel,
        &mut read_buf,
        "servernotifyregister event=server",
        &mut ignored_events,
    )
    .await?;
    let _ = ssh_command(
        &mut channel,
        &mut read_buf,
        "servernotifyregister event=channel id=0",
        &mut ignored_events,
    )
    .await?;
    let channels = ssh_command(
        &mut channel,
        &mut read_buf,
        "channellist",
        &mut ignored_events,
    )
    .await?;
    let clients = ssh_command(
        &mut channel,
        &mut read_buf,
        "clientlist -away -voice",
        &mut ignored_events,
    )
    .await?;

    // Seed initial presence silently at the `clientlist` response boundary.
    state.seed(&channels, &clients);
    let _ = snapshot_tx.send(Some(state.snapshot()));
    tracing::info!("[TEAMSPEAK PANEL] ServerQuery SSH conectado e eventos registrados");

    let mut poll_interval = tokio::time::interval(STATUS_POLL_INTERVAL);
    poll_interval.tick().await;
    let mut keepalive_interval = tokio::time::interval(KEEPALIVE_INTERVAL);
    keepalive_interval.tick().await;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    let _ = channel.data(b"quit\n".as_slice()).await;
                    return Ok(());
                }
            }
            _ = poll_interval.tick() => {
                let mut buffered_events = Vec::new();
                let rows = ssh_command(&mut channel, &mut read_buf, "clientlist -away -voice", &mut buffered_events).await?;
                let mut changed = false;
                for (name, row) in buffered_events {
                    if state.apply_event(&name, &row) {
                        changed = true;
                    }
                }
                if state.refresh_statuses(&rows) {
                    changed = true;
                }
                if changed {
                    let _ = snapshot_tx.send(Some(state.snapshot()));
                }
            }
            _ = keepalive_interval.tick() => {
                channel
                    .data(b" \n".as_slice())
                    .await
                    .map_err(|_| "Keepalive SSH falhou.".to_owned())?;
            }
            msg = channel.wait() => {
                match msg {
                    Some(russh::ChannelMsg::Data { data }) => {
                        read_buf.push_str(&String::from_utf8_lossy(&data));
                        if read_buf.len() > MAX_LINE_BUFFER_BYTES {
                            return Err("Buffer SSH excedeu o limite.".to_owned());
                        }
                        let mut changed = false;
                        while let Some(idx) = read_buf.find('\n') {
                            let line = read_buf[..idx].replace('\r', "");
                            read_buf.drain(..=idx);
                            let trimmed = line.trim();
                            if let Some(rest) = trimmed.strip_prefix("notify")
                                && let Some((event_name, body)) = rest.split_once(' ')
                            {
                                for row in parse_query_rows(body) {
                                    if state.apply_event(event_name, &row) {
                                        changed = true;
                                    }
                                }
                            }
                        }
                        if changed {
                            let _ = snapshot_tx.send(Some(state.snapshot()));
                        }
                    }
                    Some(russh::ChannelMsg::Eof | russh::ChannelMsg::Close) | None => {
                        return Err("Sessão SSH ServerQuery encerrada pelo servidor.".to_owned());
                    }
                    Some(_) => {}
                }
            }
        }
    }
}

async fn drain_banner(
    channel: &mut russh::Channel<client::Msg>,
    buf: &mut String,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining.min(Duration::from_millis(200)), channel.wait()).await
        {
            Ok(Some(russh::ChannelMsg::Data { data })) => {
                buf.push_str(&String::from_utf8_lossy(&data));
                if buf.contains("Welcome to the TeamSpeak") && buf.matches('\n').count() >= 2 {
                    buf.clear();
                    return Ok(());
                }
            }
            Ok(Some(russh::ChannelMsg::Eof | russh::ChannelMsg::Close) | None) => {
                return Err("Sessão SSH encerrada durante o banner.".to_owned());
            }
            Ok(Some(_)) => {}
            Err(_) => {
                buf.clear();
                return Ok(());
            }
        }
    }
    buf.clear();
    Ok(())
}

async fn ssh_command(
    channel: &mut russh::Channel<client::Msg>,
    read_buf: &mut String,
    command: &str,
    captured_events: &mut Vec<(String, HashMap<String, String>)>,
) -> Result<Vec<HashMap<String, String>>, String> {
    channel
        .data(format!("{command}\n").as_bytes())
        .await
        .map_err(|_| "Falha ao enviar comando SSH ServerQuery.".to_owned())?;

    let mut rows = Vec::new();
    let deadline = tokio::time::Instant::now() + COMMAND_TIMEOUT;

    loop {
        while let Some(idx) = read_buf.find('\n') {
            let line = read_buf[..idx].replace('\r', "");
            read_buf.drain(..=idx);
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed == "TS3"
                || trimmed == "TS6"
                || trimmed.starts_with("Welcome")
            {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("notify") {
                if let Some((event_name, body)) = rest.split_once(' ') {
                    for row in parse_query_rows(body) {
                        captured_events.push((event_name.to_owned(), row));
                    }
                }
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("error ") {
                let err_rows = parse_query_rows(rest);
                let id = err_rows
                    .first()
                    .and_then(|r| r.get("id"))
                    .map_or("desconhecido", String::as_str);
                if id == "0" {
                    return Ok(rows);
                }
                return Err(format!("ServerQuery recusou o comando (código {id})."));
            }
            rows.extend(parse_query_rows(trimmed));
            if rows.len() > MAX_ROWS_PER_COMMAND {
                return Err("Resposta ServerQuery excedeu limite de registros.".to_owned());
            }
        }

        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("Timeout aguardando resposta ServerQuery.".to_owned());
        }
        match tokio::time::timeout(remaining, channel.wait()).await {
            Ok(Some(russh::ChannelMsg::Data { data })) => {
                read_buf.push_str(&String::from_utf8_lossy(&data));
                if read_buf.len() > MAX_LINE_BUFFER_BYTES {
                    return Err("Buffer SSH excedeu o limite.".to_owned());
                }
            }
            Ok(Some(russh::ChannelMsg::Eof | russh::ChannelMsg::Close) | None) => {
                return Err("Sessão SSH ServerQuery encerrada.".to_owned());
            }
            Ok(Some(_)) => {}
            Err(_) => return Err("Timeout aguardando resposta ServerQuery.".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ssh_fingerprint_strictly() {
        let valid = format!("SHA256:{}", "A".repeat(43));
        assert!(is_valid_ssh_fingerprint(&valid));
        assert!(is_valid_ssh_fingerprint(&format!("{valid}=")));
        assert!(!is_valid_ssh_fingerprint(""));
        assert!(!is_valid_ssh_fingerprint("MD5:abc"));
        assert!(!is_valid_ssh_fingerprint("SHA256:short"));
    }

    #[test]
    fn presence_state_filters_serverquery_and_tracks_moves_and_mutes() {
        let mut state = PresenceState::default();
        let channels =
            parse_query_rows("cid=1 pid=0 channel_name=Lobby|cid=2 pid=0 channel_name=Jogos");
        let clients = parse_query_rows(
            "clid=10 cid=1 client_nickname=Alice client_type=0 client_input_muted=0 client_output_muted=0 client_away=0|\
             clid=11 cid=1 client_nickname=serveradmin client_type=1 client_input_muted=0 client_output_muted=0 client_away=0",
        );
        state.seed(&channels, &clients);
        assert_eq!(state.clients.len(), 1);
        assert!(state.clients.contains_key("10"));
        assert!(!state.clients.contains_key("11"));

        // Move Alice to channel 2.
        let mv = parse_query_rows("clid=10 ctid=2").pop().unwrap();
        assert!(state.apply_event("clientmoved", &mv));
        assert_eq!(state.clients["10"].channel_id, "2");
        // Duplicate move produces no change.
        assert!(!state.apply_event("clientmoved", &mv));

        // Refresh mute/away status.
        let poll = parse_query_rows(
            "clid=10 cid=2 client_nickname=Alice client_type=0 client_input_muted=1 client_output_muted=0 client_away=1",
        );
        assert!(state.refresh_statuses(&poll));
        assert!(state.clients["10"].input_muted);
        assert!(state.clients["10"].away);
        assert!(!state.refresh_statuses(&poll));
    }
}
