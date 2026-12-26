//! `SoundBot` video contracts backed by bounded `StreamForge` media operations.
use crate::shared::error::{AppError, AppResult};
use std::{path::Path, time::Duration};
use streamforge_rs::{
    CancellationToken, FrameRate, HdrMetadata, Metadata, ffmpeg::ThumbnailFormat,
};

#[derive(Debug, Clone)]
pub struct VideoProbeInfo {
    pub duration_secs: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub bitrate_bps: Option<u64>,
    pub codec: Option<String>,
    pub pixel_format: Option<String>,
    pub profile: Option<String>,
    pub is_hdr: bool,
    pub hdr: Option<HdrMetadata>,
    pub audio_language: Option<String>,
    pub audio_channel_layout: Option<String>,
    pub container: Option<String>,
}
pub fn video_info(metadata: Metadata) -> AppResult<VideoProbeInfo> {
    let video = metadata
        .tracks
        .iter()
        .find(|track| track.kind == "video")
        .ok_or_else(|| AppError::bad_request("The input contains no video stream"))?;
    let audio = metadata.tracks.iter().find(|track| track.kind == "audio");
    Ok(VideoProbeInfo {
        duration_secs: metadata
            .duration
            .map_or(0.0, |duration| duration.as_secs_f64()),
        width: video.width,
        height: video.height,
        fps: video.frame_rate.map(FrameRate::as_f64),
        bitrate_bps: video.bitrate,
        codec: video.codec.clone(),
        pixel_format: video.pixel_format.clone(),
        profile: video.profile.clone(),
        is_hdr: video.hdr.as_ref().is_some_and(|hdr| hdr.is_hdr),
        hdr: video.hdr.clone(),
        audio_language: audio.and_then(|track| track.language.clone()),
        audio_channel_layout: audio.and_then(|track| track.channel_layout.clone()),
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

#[cfg(test)]
mod tests {
    use super::*;
    use streamforge_rs::MediaTrack;

    #[test]
    fn video_info_maps_expanded_streamforge_track_metadata() {
        let metadata = Metadata {
            container: Some("matroska,webm".to_owned()),
            duration: Some(Duration::from_secs(120)),
            tracks: vec![
                MediaTrack {
                    index: 0,
                    codec: Some("hevc".to_owned()),
                    kind: "video".to_owned(),
                    width: Some(1920),
                    height: Some(1080),
                    frame_rate: FrameRate::parse_rational("30000/1001"),
                    bitrate: Some(4_500_000),
                    pixel_format: Some("yuv420p10le".to_owned()),
                    profile: Some("Main 10".to_owned()),
                    hdr: HdrMetadata::from_color_fields(
                        Some("smpte2084".to_owned()),
                        Some("bt2020".to_owned()),
                        Some("bt2020nc".to_owned()),
                    ),
                    ..MediaTrack::default()
                },
                MediaTrack {
                    index: 1,
                    codec: Some("opus".to_owned()),
                    kind: "audio".to_owned(),
                    sample_rate: Some(48_000),
                    channels: Some(6),
                    language: Some("por".to_owned()),
                    channel_layout: Some("5.1".to_owned()),
                    ..MediaTrack::default()
                },
            ],
        };

        let info = video_info(metadata).expect("video_info should succeed");
        assert!((info.duration_secs - 120.0).abs() < f64::EPSILON);
        assert_eq!(info.width, Some(1920));
        assert_eq!(info.height, Some(1080));
        assert!((info.fps.expect("fps should be mapped") - (30_000.0 / 1001.0)).abs() < 1e-6);
        assert_eq!(info.bitrate_bps, Some(4_500_000));
        assert_eq!(info.codec.as_deref(), Some("hevc"));
        assert_eq!(info.pixel_format.as_deref(), Some("yuv420p10le"));
        assert_eq!(info.profile.as_deref(), Some("Main 10"));
        assert!(info.is_hdr);
        assert_eq!(info.audio_language.as_deref(), Some("por"));
        assert_eq!(info.audio_channel_layout.as_deref(), Some("5.1"));
        assert_eq!(info.container.as_deref(), Some("matroska,webm"));
    }
}
