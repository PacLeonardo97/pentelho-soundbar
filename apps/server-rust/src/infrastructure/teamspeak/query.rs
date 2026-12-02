use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use russh::client;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::config::env::{Environment, QueryProtocol};
use crate::domain::auto_channel::{QueryChannel, QuerySnapshot, QueryUser};
use crate::infrastructure::teamspeak::escape::{escape_ts, parse_query_rows};
use crate::shared::error::{AppError, AppResult};

const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct QueryConfig {
    pub host: String,
    pub port: u16,
    pub server_id: u64,
    pub protocol: QueryProtocol,
    pub user: String,
    pub password: String,
    pub host_fingerprint: String,
}

impl QueryConfig {
    pub fn from_env(env: &Environment) -> AppResult<Self> {
        if env.ts_query_host.is_empty()
            || env.ts_query_user.is_empty()
            || env.ts_query_password.is_empty()
        {
            return Err(AppError::bad_request(
                "Configure TS_QUERY_HOST, TS_QUERY_USER e TS_QUERY_PASSWORD para monitorar usuários sem áudio",
            ));
        }
        Ok(Self {
            host: env.ts_query_host.clone(),
            port: env.ts_query_port,
            server_id: env.ts_query_server_id,
            protocol: env.ts_query_protocol.clone(),
            user: env.ts_query_user.clone(),
            password: env.ts_query_password.clone(),
            host_fingerprint: env.ts_query_host_fingerprint.clone(),
        })
    }
}

pub async fn fetch_server_query_snapshot(cfg: &QueryConfig) -> AppResult<QuerySnapshot> {
    match cfg.protocol {
        QueryProtocol::Raw => fetch_raw_snapshot(cfg).await,
        QueryProtocol::Ssh => fetch_ssh_snapshot(cfg).await,
    }
}

async fn fetch_raw_snapshot(cfg: &QueryConfig) -> AppResult<QuerySnapshot> {
    let addr = format!("{}:{}", cfg.host, cfg.port);
    let stream = tokio::time::timeout(QUERY_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| AppError::service_unavailable("Timeout conectando ao ServerQuery raw"))?
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha no ServerQuery raw {addr}: {err}"))
        })?;

    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    // Consume TeamSpeak banner (2 lines).
    let _ = read_line_timeout(&mut reader).await?;
    let _ = read_line_timeout(&mut reader).await?;

    let login_cmd = format!(
        "login {} {}",
        escape_ts(&cfg.user),
        escape_ts(&cfg.password)
    );
    let _ = raw_command(&mut reader, &mut write_half, &login_cmd).await?;
    let _ = raw_command(
        &mut reader,
        &mut write_half,
        &format!("use sid={}", cfg.server_id),
    )
    .await?;

    let clients = raw_command(&mut reader, &mut write_half, "clientlist -uid").await?;
    let channels = raw_command(&mut reader, &mut write_half, "channellist").await?;
    let _ = write_half.write_all(b"quit\n").await;

    Ok(build_snapshot(&clients, &channels))
}

async fn raw_command(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
    cmd: &str,
) -> AppResult<Vec<HashMap<String, String>>> {
    writer
        .write_all(format!("{cmd}\n").as_bytes())
        .await
        .map_err(|err| AppError::service_unavailable(format!("Falha ao enviar comando: {err}")))?;
    writer.flush().await?;

    let mut rows = Vec::new();
    loop {
        let line = read_line_timeout(reader).await?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("error ") {
            if !rest.starts_with("id=0 ") && rest != "id=0" {
                return Err(AppError::service_unavailable(format!(
                    "ServerQuery erro em {cmd}: {trimmed}"
                )));
            }
            break;
        }
        rows.extend(parse_query_rows(trimmed));
    }
    Ok(rows)
}

async fn read_line_timeout(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
) -> AppResult<String> {
    let mut line = String::new();
    tokio::time::timeout(QUERY_TIMEOUT, reader.read_line(&mut line))
        .await
        .map_err(|_| AppError::service_unavailable("Timeout aguardando resposta ServerQuery"))?
        .map_err(|err| {
            AppError::service_unavailable(format!("Erro de leitura ServerQuery: {err}"))
        })?;
    Ok(line)
}

struct SshQueryHandler {
    expected_fingerprint: String,
}

impl client::Handler for SshQueryHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> impl std::future::Future<Output = Result<bool, Self::Error>> + Send {
        if self.expected_fingerprint.is_empty() {
            return std::future::ready(Ok(true));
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
        std::future::ready(Ok(actual == self.expected_fingerprint))
    }
}

async fn fetch_ssh_snapshot(cfg: &QueryConfig) -> AppResult<QuerySnapshot> {
    let ssh_config = Arc::new(client::Config {
        inactivity_timeout: Some(QUERY_TIMEOUT),
        ..Default::default()
    });
    let handler = SshQueryHandler {
        expected_fingerprint: cfg.host_fingerprint.clone(),
    };
    let mut handle = tokio::time::timeout(
        QUERY_TIMEOUT,
        client::connect(ssh_config, (cfg.host.as_str(), cfg.port), handler),
    )
    .await
    .map_err(|_| {
        AppError::service_unavailable(format!(
            "Timeout na conexão SSH ServerQuery {}:{}",
            cfg.host, cfg.port
        ))
    })?
    .map_err(|err| {
        AppError::service_unavailable(format!(
            "Falha na conexão SSH ServerQuery {}:{}: {err}",
            cfg.host, cfg.port
        ))
    })?;

    let auth_res = handle
        .authenticate_password(&cfg.user, &cfg.password)
        .await
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha de autenticação SSH ServerQuery: {err}"))
        })?;
    if !auth_res.success() {
        return Err(AppError::unauthorized(
            "Credenciais SSH ServerQuery recusadas",
        ));
    }

    let mut channel = handle.channel_open_session().await.map_err(|err| {
        AppError::service_unavailable(format!("Falha ao abrir canal SSH ServerQuery: {err}"))
    })?;
    channel.request_shell(false).await.map_err(|err| {
        AppError::service_unavailable(format!("Falha ao abrir shell SSH ServerQuery: {err}"))
    })?;

    let script = format!(
        "use sid={}\nclientlist -uid\nchannellist\nquit\n",
        cfg.server_id
    );
    channel.data(script.as_bytes()).await.map_err(|err| {
        AppError::service_unavailable(format!("Falha ao enviar comandos SSH: {err}"))
    })?;

    let mut output = String::new();
    while let Ok(Some(msg)) = tokio::time::timeout(QUERY_TIMEOUT, channel.wait()).await {
        match msg {
            russh::ChannelMsg::Data { data } => {
                output.push_str(&String::from_utf8_lossy(&data));
            }
            russh::ChannelMsg::Eof | russh::ChannelMsg::Close => break,
            _ => {}
        }
    }

    let mut client_rows = Vec::new();
    let mut channel_rows = Vec::new();
    for line in output.lines().map(str::trim) {
        if line.contains("clid=") && line.contains("client_unique_identifier=") {
            client_rows.extend(parse_query_rows(line));
        } else if line.contains("cid=") && line.contains("channel_name=") {
            channel_rows.extend(parse_query_rows(line));
        }
    }

    Ok(build_snapshot(&client_rows, &channel_rows))
}

pub fn build_snapshot<S: std::hash::BuildHasher>(
    client_rows: &[HashMap<String, String, S>],
    channel_rows: &[HashMap<String, String, S>],
) -> QuerySnapshot {
    let users = client_rows
        .iter()
        .filter(|row| row.get("client_type").map(String::as_str) != Some("1"))
        .filter_map(|row| {
            let client_id = row
                .get("clid")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let uid = row.get("client_unique_identifier")?.clone();
            let channel_id = row.get("cid")?.clone();
            Some(QueryUser {
                client_id,
                uid,
                channel_id,
            })
        })
        .collect();

    let channels = channel_rows
        .iter()
        .filter_map(|row| {
            let id = row.get("cid")?.clone();
            let name = row.get("channel_name")?.clone();
            Some(QueryChannel { id, name })
        })
        .collect();

    QuerySnapshot { users, channels }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_snapshot_excluding_server_query_clients() {
        let clients = parse_query_rows(
            "clid=1 cid=2 client_type=0 client_unique_identifier=u1|\
             clid=2 cid=2 client_type=1 client_unique_identifier=serveradmin",
        );
        let channels = parse_query_rows("cid=2 channel_name=General");
        let snap = build_snapshot(&clients, &channels);
        assert_eq!(snap.users.len(), 1);
        assert_eq!(snap.users[0].uid, "u1");
        assert_eq!(snap.channels.len(), 1);
        assert_eq!(snap.channels[0].name, "General");
    }
}
