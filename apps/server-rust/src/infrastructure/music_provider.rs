use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use utoipa::ToSchema;

use crate::infrastructure::repositories::music::NewMusicTrack;
use crate::shared::error::{AppError, AppResult};

pub const MUSIC_MAX_PLAYLIST_SIZE: i64 = 100;
pub const MUSIC_SEARCH_LIMIT: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MusicSearchResult {
    pub provider: String,
    pub provider_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub thumbnail: Option<String>,
    pub url: String,
    pub playable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicProviderKind {
    Youtube,
    YoutubeMusic,
    Spotify,
}

impl MusicProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Youtube => "youtube",
            Self::YoutubeMusic => "youtube_music",
            Self::Spotify => "spotify",
        }
    }
}

/// Validates and classifies a music URL against the strict allowlist of supported hosts,
/// rejecting non-HTTPS schemes, credentials in URLs, and arbitrary SSRF hosts.
pub fn classify_music_url(raw: &str) -> AppResult<(MusicProviderKind, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 500 || !trimmed.starts_with("https://") {
        return Err(AppError::bad_request("URL inválida"));
    }
    let after_scheme = &trimmed["https://".len()..];
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.contains('@') || authority.is_empty() {
        return Err(AppError::bad_request("URL inválida"));
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let kind = match host.as_str() {
        "music.youtube.com" => MusicProviderKind::YoutubeMusic,
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be" => {
            MusicProviderKind::Youtube
        }
        "open.spotify.com" => MusicProviderKind::Spotify,
        _ => return Err(AppError::bad_request("URL de provedor não suportado")),
    };

    Ok((kind, trimmed.to_owned()))
}

#[derive(Debug, Deserialize)]
struct YtDlpEntry {
    id: Option<String>,
    title: Option<String>,
    uploader: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration: Option<f64>,
    thumbnail: Option<String>,
    webpage_url: Option<String>,
    url: Option<String>,
}

pub async fn search_with_ytdlp(
    query: &str,
    provider: &str,
    limit: usize,
    timeout_secs: u32,
) -> AppResult<Vec<MusicSearchResult>> {
    let target = format!("ytsearch{limit}:{query}");
    let out = run_ytdlp(
        &[
            "--flat-playlist",
            "--dump-json",
            "--no-warnings",
            "--skip-download",
            &target,
        ],
        timeout_secs,
    )
    .await?;

    let provider_name = if provider == "youtube_music" {
        "youtube_music"
    } else {
        "youtube"
    };

    let mut results = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(entry) = serde_json::from_str::<YtDlpEntry>(line)
            && let Some(item) = map_ytdlp_entry(entry, provider_name)
        {
            results.push(item);
        }
    }
    Ok(results)
}

pub async fn resolve_with_ytdlp(
    url: &str,
    kind: MusicProviderKind,
    timeout_secs: u32,
) -> AppResult<NewMusicTrack> {
    if kind == MusicProviderKind::Spotify {
        return Err(AppError::bad_request(
            "Spotify fornece apenas metadados; selecione uma fonte de áudio autorizada",
        ));
    }
    let out = run_ytdlp(
        &[
            "--dump-json",
            "--no-playlist",
            "--no-warnings",
            "--skip-download",
            url,
        ],
        timeout_secs,
    )
    .await?;

    let line = out
        .lines()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| AppError::bad_request("Nenhum metadado retornado pelo yt-dlp"))?;
    let entry: YtDlpEntry = serde_json::from_str(line)
        .map_err(|_| AppError::bad_request("Metadados inválidos retornados pelo yt-dlp"))?;
    let mapped = map_ytdlp_entry(entry, kind.as_str())
        .ok_or_else(|| AppError::bad_request("Faixa inválida"))?;

    Ok(NewMusicTrack {
        provider: mapped.provider,
        provider_id: mapped.provider_id,
        title: mapped.title,
        artist: mapped.artist,
        album: mapped.album,
        duration_ms: mapped.duration_ms,
        thumbnail: mapped.thumbnail,
        url: mapped.url,
        playable: mapped.playable,
    })
}

async fn run_ytdlp(args: &[&str], timeout_secs: u32) -> AppResult<String> {
    let mut cmd = Command::new("yt-dlp");
    cmd.args(args).kill_on_drop(true);
    let timeout = Duration::from_secs(u64::from(timeout_secs.max(1)));

    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| AppError::service_unavailable("Tempo limite excedido ao consultar yt-dlp"))?
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::service_unavailable("yt-dlp não encontrado no servidor")
            } else {
                AppError::service_unavailable(format!("Falha ao executar yt-dlp: {err}"))
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::bad_request(format!(
            "Falha ao resolver mídia: {}",
            stderr.trim()
        )));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn map_ytdlp_entry(entry: YtDlpEntry, provider: &str) -> Option<MusicSearchResult> {
    let provider_id = entry.id?;
    let title = entry.title.unwrap_or_else(|| "Sem título".to_owned());
    let url = entry
        .webpage_url
        .or(entry.url)
        .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={provider_id}"));
    #[allow(clippy::cast_possible_truncation)]
    let duration_ms = entry
        .duration
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| (d * 1000.0).round() as i64);

    Some(MusicSearchResult {
        provider: provider.to_owned(),
        provider_id,
        title,
        artist: entry.artist.or(entry.uploader),
        album: entry.album,
        duration_ms,
        thumbnail: entry.thumbnail,
        url,
        playable: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_allowed_music_urls_and_blocks_ssrf() {
        assert_eq!(
            classify_music_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
                .expect("yt")
                .0,
            MusicProviderKind::Youtube
        );
        assert_eq!(
            classify_music_url("https://music.youtube.com/watch?v=abc")
                .expect("ytm")
                .0,
            MusicProviderKind::YoutubeMusic
        );
        assert_eq!(
            classify_music_url("https://open.spotify.com/track/123")
                .expect("spotify")
                .0,
            MusicProviderKind::Spotify
        );
        assert!(classify_music_url("http://127.0.0.1/secret").is_err());
        assert!(classify_music_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(classify_music_url("https://user@youtube.com/watch?v=1").is_err());
    }
}
