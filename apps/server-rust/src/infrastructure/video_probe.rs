use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use tokio::process::Command;

use crate::shared::error::{AppError, AppResult};

const VIDEO_PROBE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct VideoProbeInfo {
    pub duration_secs: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codec: Option<String>,
    pub container: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeVideoOutput {
    #[serde(default)]
    streams: Vec<FfprobeVideoStream>,
    format: Option<FfprobeVideoFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeVideoStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct FfprobeVideoFormat {
    format_name: Option<String>,
    duration: Option<String>,
}

pub async fn probe_video(path: &Path) -> AppResult<VideoProbeInfo> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=format_name,duration:stream=codec_type,codec_name,width,height",
        "-of",
        "json",
    ])
    .arg(path)
    .kill_on_drop(true);

    let output = tokio::time::timeout(VIDEO_PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::bad_request("Tempo limite excedido ao analisar vídeo"))?
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha ao executar FFprobe para vídeo: {err}"))
        })?;

    if !output.status.success() {
        return Err(AppError::bad_request("Arquivo de vídeo inválido"));
    }

    let parsed: FfprobeVideoOutput = serde_json::from_slice(&output.stdout)
        .map_err(|_| AppError::bad_request("Metadados de vídeo inválidos"))?;
    let video_stream = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or_else(|| AppError::bad_request("O arquivo não contém faixa de vídeo"))?;

    let duration_secs = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);

    Ok(VideoProbeInfo {
        duration_secs,
        width: video_stream.width,
        height: video_stream.height,
        codec: video_stream.codec_name.clone(),
        container: parsed.format.and_then(|f| f.format_name),
    })
}

pub async fn generate_thumbnail(video_path: &Path, thumb_path: &Path) -> AppResult<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-ss", "00:00:01", "-i"])
        .arg(video_path)
        .args(["-frames:v", "1", "-vf", "scale=480:-1", "-q:v", "4"])
        .arg(thumb_path)
        .kill_on_drop(true);

    let output = tokio::time::timeout(VIDEO_PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| AppError::service_unavailable("Timeout gerando thumbnail"))?
        .map_err(|err| AppError::service_unavailable(format!("Falha ao executar FFmpeg: {err}")))?;

    if !output.status.success() {
        return Err(AppError::internal(
            "Não foi possível gerar thumbnail do vídeo",
        ));
    }
    Ok(())
}
