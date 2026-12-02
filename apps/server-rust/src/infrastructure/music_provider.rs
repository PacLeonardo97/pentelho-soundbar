use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use utoipa::ToSchema;

use crate::infrastructure::repositories::music::NewMusicTrack;
use crate::infrastructure::repositories::video::VideoItem;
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
    description: Option<String>,
    uploader: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration: Option<f64>,
    width: Option<i64>,
    height: Option<i64>,
    fps: Option<f64>,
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

/// Validates and normalizes a `YouTube` video URL (including `?v=...&t=1s`, `youtu.be/...`, `/shorts/...`, `/embed/...`).
/// Returns `(video_id, canonical_url)`.
pub fn normalize_youtube_video_url(raw: &str) -> AppResult<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(AppError::bad_request("URL do YouTube inválida"));
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| AppError::bad_request("URL do YouTube não permitida"))?;
    let (authority, path_and_query) = match after_scheme.find('/') {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, "/"),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err(AppError::bad_request("URL do YouTube não permitida"));
    }
    let host = authority.to_ascii_lowercase();
    let allowed = matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" | "youtu.be"
    );
    if !allowed {
        return Err(AppError::bad_request("URL do YouTube não permitida"));
    }

    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, q.split('#').next().unwrap_or("")),
        None => (path_and_query.split('#').next().unwrap_or(""), ""),
    };

    let candidate = if host == "youtu.be" {
        path.trim_start_matches('/').split('/').next()
    } else if let Some(rest) = path
        .strip_prefix("/shorts/")
        .or_else(|| path.strip_prefix("/embed/"))
        .or_else(|| path.strip_prefix("/live/"))
    {
        rest.split('/').next()
    } else if path == "/watch" {
        query.split('&').find_map(|pair| pair.strip_prefix("v="))
    } else {
        None
    };

    let id = candidate
        .filter(|id| {
            id.len() == 11
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .ok_or_else(|| AppError::bad_request("ID do YouTube inválido"))?;

    Ok((
        id.to_owned(),
        format!("https://www.youtube.com/watch?v={id}"),
    ))
}

/// Resolves a single `YouTube` video URL into a `VideoItem` via `yt-dlp`.
pub async fn resolve_youtube_video_with_ytdlp(
    raw_url: &str,
    timeout_secs: u32,
) -> AppResult<VideoItem> {
    let (_id, canonical) = normalize_youtube_video_url(raw_url)?;
    let out = run_ytdlp(
        &[
            "--dump-json",
            "--no-playlist",
            "--no-warnings",
            "--skip-download",
            &canonical,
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
    map_ytdlp_video_entry(entry).ok_or_else(|| AppError::bad_request("Vídeo do YouTube inválido"))
}

/// Searches `YouTube` videos via `yt-dlp`, or resolves directly when `query` is a `YouTube` URL.
pub async fn search_youtube_videos_with_ytdlp(
    query: &str,
    limit: usize,
    timeout_secs: u32,
) -> AppResult<Vec<VideoItem>> {
    let trimmed = query.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let item = resolve_youtube_video_with_ytdlp(trimmed, timeout_secs).await?;
        return Ok(vec![item]);
    }
    let target = format!("ytsearch{limit}:{trimmed}");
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

    let mut results = Vec::new();
    for line in out.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(entry) = serde_json::from_str::<YtDlpEntry>(line)
            && let Some(item) = map_ytdlp_video_entry(entry)
        {
            results.push(item);
        }
    }
    Ok(results)
}

/// Resolves a direct playable audio stream URL from `yt-dlp` for `ffmpeg`.
pub async fn resolve_audio_stream_url(url: &str, timeout_secs: u32) -> AppResult<String> {
    let out = run_ytdlp(
        &[
            "-f",
            "bestaudio/best",
            "--get-url",
            "--no-playlist",
            "--no-warnings",
            url,
        ],
        timeout_secs,
    )
    .await?;
    out.lines()
        .map(str::trim)
        .find(|l| l.starts_with("https://") || l.starts_with("http://"))
        .map(ToOwned::to_owned)
        .ok_or_else(|| AppError::service_unavailable("Não foi possível obter URL de áudio"))
}

/// Resolves direct video (+ optional separate audio) stream URLs from `YouTube` via `yt-dlp`.
pub async fn resolve_youtube_video_stream_urls(
    url: &str,
    timeout_secs: u32,
) -> AppResult<(String, Option<String>)> {
    let (_id, canonical) = normalize_youtube_video_url(url)?;
    let out = run_ytdlp(
        &[
            "-f",
            "bestvideo[height<=720]+bestaudio/best[height<=720]/best",
            "--get-url",
            "--no-playlist",
            "--no-warnings",
            &canonical,
        ],
        timeout_secs,
    )
    .await?;
    let mut urls = out
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("https://") || l.starts_with("http://"))
        .map(ToOwned::to_owned);
    let video_url = urls
        .next()
        .ok_or_else(|| AppError::service_unavailable("Não foi possível obter URL de vídeo"))?;
    let audio_url = urls.next();
    Ok((video_url, audio_url))
}

fn map_ytdlp_video_entry(entry: YtDlpEntry) -> Option<VideoItem> {
    let id = entry.id?;
    if id.len() != 11
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let title = entry.title.unwrap_or_else(|| "Sem título".to_owned());
    let description = entry.description.unwrap_or_default();
    let duration = entry
        .duration
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);
    let source_url = format!("https://www.youtube.com/watch?v={id}");
    let thumbnail_url = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");

    Some(VideoItem {
        id,
        title,
        description,
        provider: "youtube".to_owned(),
        mime_type: "video/mp4".to_owned(),
        duration,
        size_bytes: 0,
        width: entry.width.unwrap_or(0),
        height: entry.height.unwrap_or(0),
        fps: entry.fps.unwrap_or(0.0),
        thumbnail_url,
        created_at: String::new(),
        source_url: Some(source_url),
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

    #[test]
    fn normalizes_youtube_video_urls_including_timestamp() {
        assert_eq!(
            normalize_youtube_video_url("https://www.youtube.com/watch?v=BZmHecQXjcY&t=1s")
                .expect("watch url"),
            (
                "BZmHecQXjcY".to_owned(),
                "https://www.youtube.com/watch?v=BZmHecQXjcY".to_owned()
            )
        );
        assert_eq!(
            normalize_youtube_video_url("https://youtu.be/BZmHecQXjcY?t=42").expect("short url"),
            (
                "BZmHecQXjcY".to_owned(),
                "https://www.youtube.com/watch?v=BZmHecQXjcY".to_owned()
            )
        );
        assert_eq!(
            normalize_youtube_video_url("https://youtube.com/shorts/BZmHecQXjcY").expect("shorts"),
            (
                "BZmHecQXjcY".to_owned(),
                "https://www.youtube.com/watch?v=BZmHecQXjcY".to_owned()
            )
        );
        assert!(normalize_youtube_video_url("http://127.0.0.1/watch?v=BZmHecQXjcY").is_err());
    }
}
