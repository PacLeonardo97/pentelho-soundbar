use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use utoipa::ToSchema;

use crate::infrastructure::teamspeak::client::{TeamSpeakManager, avatar_md5_hex};
use crate::infrastructure::teamspeak::escape::escape_ts;
use crate::shared::error::{AppError, AppResult};

pub const DEFAULT_BOT_AVATAR: &[u8] = include_bytes!("../../../assets/bot-avatar.png");
pub const MAX_BOT_AVATAR_BYTES: usize = 200_000;
const CUSTOM_AVATAR_FILENAME: &str = "bot-avatar.bin";
const NIBBLE_LETTERS: &[u8; 16] = b"abcdefghijklmnop";

static NEXT_CLIENT_FTFID: AtomicU16 = AtomicU16::new(1);

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BotAvatarResult {
    pub mode: String,
    pub md5: String,
    pub bytes: usize,
    pub custom: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
}

pub fn custom_avatar_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CUSTOM_AVATAR_FILENAME)
}

/// Validates image magic bytes and returns the matching MIME type.
pub fn detect_avatar_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[..3] == [0xff, 0xd8, 0xff] {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

/// Encodes a `TeamSpeak` Base64 UID into the `avatar_<a..p>` file name used by TS3/TS6 storage.
pub fn avatar_file_name_from_uid(uid: &str) -> Option<String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(uid.trim())
        .ok()?;
    if raw.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(7 + raw.len() * 2);
    out.push_str("avatar_");
    for byte in raw {
        out.push(char::from(NIBBLE_LETTERS[usize::from(byte >> 4)]));
        out.push(char::from(NIBBLE_LETTERS[usize::from(byte & 0x0f)]));
    }
    Some(out)
}

/// Loads the active bot avatar (custom image in `data_dir` if present, otherwise bundled PNG).
pub fn load_bot_avatar(data_dir: &Path) -> (Vec<u8>, &'static str, bool) {
    let path = custom_avatar_path(data_dir);
    if let Ok(bytes) = std::fs::read(&path)
        && let Some(mime) = detect_avatar_mime(&bytes)
    {
        return (bytes, mime, true);
    }
    (DEFAULT_BOT_AVATAR.to_vec(), "image/png", false)
}

/// Validates and persists a custom bot avatar image in `data_dir`.
pub fn save_bot_avatar(data_dir: &Path, bytes: &[u8]) -> AppResult<&'static str> {
    if bytes.is_empty() {
        return Err(AppError::bad_request("Arquivo de avatar vazio"));
    }
    if bytes.len() > MAX_BOT_AVATAR_BYTES {
        return Err(AppError::bad_request(format!(
            "Avatar excede o limite de {} KB do TeamSpeak",
            MAX_BOT_AVATAR_BYTES / 1000
        )));
    }
    let mime = detect_avatar_mime(bytes).ok_or_else(|| {
        AppError::bad_request("Formato de imagem inválido (use PNG, JPEG, WEBP ou GIF)")
    })?;
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(custom_avatar_path(data_dir), bytes)?;
    Ok(mime)
}

/// Removes any custom bot avatar, restoring the bundled default image.
pub fn reset_bot_avatar(data_dir: &Path) -> AppResult<()> {
    let path = custom_avatar_path(data_dir);
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// Uploads the active bot avatar to the connected `TeamSpeak` 3 / 6 server (supporting both
/// TS6 S3 file transfer and classic `ftinitupload` TCP transfer) and updates `client_flag_avatar`.
pub async fn upload_bot_avatar(
    teamspeak: &TeamSpeakManager,
    data_dir: &Path,
) -> AppResult<BotAvatarResult> {
    let (bytes, _mime, custom) = load_bot_avatar(data_dir);
    let md5 = avatar_md5_hex(&bytes);
    let (host, server_version, extensions) = teamspeak.server_info().ok_or_else(|| {
        AppError::conflict("Bot desconectado do TeamSpeak para atualizar o avatar")
    })?;

    let uses_s3 = extensions.iter().any(|e| e == "s3");
    let mode = if uses_s3
        && let Some(uid) = teamspeak.own_uid()
        && let Some(avatar_name) = avatar_file_name_from_uid(&uid)
    {
        match upload_s3_avatar(teamspeak, &avatar_name, &bytes, &md5).await {
            Ok(()) => "s3".to_owned(),
            Err(err) => {
                tracing::warn!(error = %err, "TS6 S3 avatar upload failed; falling back to classic ftinitupload");
                upload_classic_avatar(teamspeak, &host, &bytes, &md5).await?;
                "classic".to_owned()
            }
        }
    } else {
        upload_classic_avatar(teamspeak, &host, &bytes, &md5).await?;
        "classic".to_owned()
    };

    tracing::info!(
        %mode,
        %md5,
        bytes = bytes.len(),
        custom,
        "TeamSpeak bot avatar updated"
    );

    Ok(BotAvatarResult {
        mode,
        md5,
        bytes: bytes.len(),
        custom,
        server_version,
    })
}

async fn upload_s3_avatar(
    teamspeak: &TeamSpeakManager,
    avatar_name: &str,
    bytes: &[u8],
    md5: &str,
) -> AppResult<()> {
    let key = format!("/{avatar_name}");
    let presign_cmd = format!(
        "s3ft_getpresignedurl chid=0 chpw=|key={} verb=PUT length={}",
        escape_ts(&key),
        bytes.len()
    );
    let rows = teamspeak.exec_command_rows(presign_cmd).await?;
    let url = rows
        .iter()
        .find_map(|row| row.get("url").filter(|u| !u.is_empty()))
        .cloned()
        .ok_or_else(|| AppError::service_unavailable("TS6 não retornou URL pré-assinada S3"))?;

    let mut child = tokio::process::Command::new("curl")
        .args([
            "-fsS",
            "--max-time",
            "15",
            "-X",
            "PUT",
            "--data-binary",
            "@-",
            &url,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| AppError::service_unavailable(format!("Falha ao iniciar curl S3: {err}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(bytes).await?;
        let _ = stdin.shutdown().await;
    }
    let output = tokio::time::timeout(Duration::from_secs(16), child.wait_with_output())
        .await
        .map_err(|_| AppError::service_unavailable("Timeout no upload S3 do avatar"))?
        .map_err(|err| AppError::service_unavailable(format!("Falha no upload S3: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::service_unavailable(format!(
            "Upload S3 recusado: {}",
            stderr.trim()
        )));
    }

    let _ = teamspeak
        .exec_command_rows("s3ft_upload_done_notification chid=0 chpw=".to_owned())
        .await?;
    teamspeak
        .exec_command_rows(format!("clientupdate client_flag_avatar={md5}"))
        .await?;
    Ok(())
}

async fn upload_classic_avatar(
    teamspeak: &TeamSpeakManager,
    host: &str,
    bytes: &[u8],
    md5: &str,
) -> AppResult<()> {
    let ftfid = NEXT_CLIENT_FTFID.fetch_add(1, Ordering::Relaxed).max(1);
    let name = format!("/avatar_{md5}");
    let cmd = format!(
        "ftinitupload clientftfid={ftfid} name={} cid=0 cpw= size={} overwrite=1 resume=0 proto=0",
        escape_ts(&name),
        bytes.len()
    );
    let info = teamspeak.init_file_upload(cmd).await?;
    let ftkey = info
        .get("ftkey")
        .filter(|k| !k.is_empty())
        .ok_or_else(|| AppError::service_unavailable("TeamSpeak não retornou ftkey de upload"))?;
    let port: u16 = info
        .get("port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(30033);

    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut tcp = tokio::time::timeout(Duration::from_secs(8), TcpStream::connect(&target))
        .await
        .map_err(|_| AppError::service_unavailable("Timeout conectando à porta FT do TeamSpeak"))?
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha ao conectar FT ({target}): {err}"))
        })?;

    tcp.write_all(ftkey.as_bytes()).await?;
    tcp.write_all(bytes).await?;
    tcp.flush().await?;
    let _ = tcp.shutdown().await;

    // Brief pause so the server finalizes writing the avatar file before clientupdate.
    tokio::time::sleep(Duration::from_millis(120)).await;
    teamspeak
        .exec_command_rows(format!("clientupdate client_flag_avatar={md5}"))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_uid_to_teamspeak_avatar_file_name_and_validates_default_png() {
        assert_eq!(detect_avatar_mime(DEFAULT_BOT_AVATAR), Some("image/png"));
        assert!(DEFAULT_BOT_AVATAR.len() <= MAX_BOT_AVATAR_BYTES);
        // Base64 of [0x00, 0x0f, 0xff] is "AA//" -> nibbles: aa, ap, pp
        assert_eq!(
            avatar_file_name_from_uid("AA//").as_deref(),
            Some("avatar_aaappp")
        );
        assert!(detect_avatar_mime(b"not an image").is_none());
    }
}
