//! `SoundBot` video contracts backed by bounded `StreamForge` media operations.
use crate::shared::error::{AppError, AppResult};
use std::{path::Path, time::Duration};
use streamforge_rs::{CancellationToken, Metadata, ffmpeg::ThumbnailFormat};

#[derive(Debug, Clone)]
pub struct VideoProbeInfo {
    pub duration_secs: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codec: Option<String>,
    pub container: Option<String>,
}
pub fn video_info(metadata: Metadata) -> AppResult<VideoProbeInfo> {
    let video = metadata
        .tracks
        .iter()
        .find(|track| track.kind == "video")
        .ok_or_else(|| AppError::bad_request("The input contains no video stream"))?;
    Ok(VideoProbeInfo {
        duration_secs: metadata
            .duration
            .map_or(0.0, |duration| duration.as_secs_f64()),
        width: video.width,
        height: video.height,
        codec: video.codec.clone(),
        container: metadata.container,
    })
}
pub async fn probe_video(path: &Path) -> AppResult<VideoProbeInfo> {
    let metadata = super::streamforge_media::video()?
        .probe(path, &CancellationToken::new())
        .await
        .map_err(super::streamforge_media::media_error)?;
    video_info(metadata)
}
pub async fn generate_thumbnail(video_path: &Path, thumb_path: &Path) -> AppResult<()> {
    let bytes = super::streamforge_media::video()?
        .thumbnail_as(
            video_path,
            Duration::from_secs(1),
            480,
            ThumbnailFormat::Jpeg,
            &CancellationToken::new(),
        )
        .await
        .map_err(super::streamforge_media::media_error)?;
    // SoundBot owns this destination and its existing regeneration policy.
    tokio::fs::write(thumb_path, bytes).await?;
    Ok(())
}
