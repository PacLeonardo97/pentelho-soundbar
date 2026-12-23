use std::path::Path;

use streamforge_rs::Metadata;

use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFileInfo {
    pub duration_ms: i64,
    pub extension: &'static str,
    pub mime_type: &'static str,
}

struct AllowedFormat {
    extension: &'static str,
    mime_type: &'static str,
    formats: &'static [&'static str],
    codecs: &'static [&'static str],
}

const ALLOWED_FORMATS: &[AllowedFormat] = &[
    AllowedFormat {
        extension: "mp3",
        mime_type: "audio/mpeg",
        formats: &["mp3"],
        codecs: &["mp3"],
    },
    AllowedFormat {
        extension: "ogg",
        mime_type: "audio/ogg",
        formats: &["ogg"],
        codecs: &["opus", "vorbis", "flac"],
    },
    AllowedFormat {
        extension: "wav",
        mime_type: "audio/wav",
        formats: &["wav"],
        codecs: &[
            "pcm_s16le",
            "pcm_s24le",
            "pcm_s32le",
            "pcm_f32le",
            "pcm_f64le",
        ],
    },
    AllowedFormat {
        extension: "flac",
        mime_type: "audio/flac",
        formats: &["flac"],
        codecs: &["flac"],
    },
    AllowedFormat {
        extension: "m4a",
        mime_type: "audio/mp4",
        formats: &["mov", "mp4", "m4a"],
        codecs: &["aac", "alac"],
    },
];

pub async fn inspect_audio(path: &Path, max_duration_seconds: u32) -> AppResult<AudioFileInfo> {
    let metadata = super::streamforge_media::audio()?
        .probe(path, &streamforge_rs::CancellationToken::new())
        .await
        .map_err(super::streamforge_media::media_error)?;
    inspect_metadata(&metadata, max_duration_seconds)
}

pub async fn trim_audio(
    input: &Path,
    output: &Path,
    start_ms: u64,
    duration_ms: u64,
) -> AppResult<()> {
    trim_audio_with(
        super::streamforge_media::audio()?,
        input,
        output,
        start_ms,
        duration_ms,
    )
    .await
}

/// Trim using a caller-supplied `StreamForge` process pool.
pub async fn trim_audio_with(
    ffmpeg: &streamforge_rs::ffmpeg::Ffmpeg,
    input: &Path,
    output: &Path,
    start_ms: u64,
    duration_ms: u64,
) -> AppResult<()> {
    use std::time::Duration;
    use streamforge_rs::ffmpeg::{AudioCodec, Container, Encode, VideoCodec};

    ffmpeg
        .convert(
            input,
            output,
            &Encode {
                video: VideoCodec::Copy,
                audio: AudioCodec::Aac,
                container: Container::Mp4,
                seek: Some(Duration::from_millis(start_ms)),
                duration: Some(Duration::from_millis(duration_ms)),
                threads: Some(1),
                video_bitrate: None,
                volume: None,
            },
            &streamforge_rs::CancellationToken::new(),
        )
        .await
        .map_err(super::streamforge_media::media_error)
}

fn inspect_metadata(metadata: &Metadata, max_duration_seconds: u32) -> AppResult<AudioFileInfo> {
    let audio_streams: Vec<_> = metadata
        .tracks
        .iter()
        .filter(|track| track.kind == "audio")
        .collect();
    let has_video = metadata.tracks.iter().any(|track| track.kind == "video");
    if audio_streams.len() != 1 || has_video {
        return Err(AppError::bad_request(
            "O arquivo deve conter uma única faixa de áudio e nenhum vídeo",
        ));
    }

    let codec = audio_streams[0].codec.as_deref().unwrap_or("");
    let formats: Vec<&str> = metadata
        .container
        .as_deref()
        .map_or_default(|s| s.split(',').collect());

    let matched = ALLOWED_FORMATS
        .iter()
        .find(|spec| {
            spec.formats.iter().any(|f| formats.contains(f)) && spec.codecs.contains(&codec)
        })
        .ok_or_else(|| {
            AppError::bad_request(
                "Formato não aceito. Envie MP3, OGG (Opus/Vorbis), WAV, FLAC ou M4A.",
            )
        })?;

    let duration_secs = metadata
        .duration
        .map_or(f64::NAN, |duration| duration.as_secs_f64());

    let duration_ms_f64 = (duration_secs * 1000.0).round();
    #[allow(clippy::cast_possible_truncation)]
    let duration_ms = duration_ms_f64 as i64;
    let max_ms = i64::from(max_duration_seconds) * 1000;
    if !duration_secs.is_finite() || duration_ms < 1 || duration_ms > max_ms {
        return Err(AppError::bad_request(format!(
            "Duração inválida ou acima do limite de {max_duration_seconds} segundos"
        )));
    }

    Ok(AudioFileInfo {
        duration_ms,
        extension: matched.extension,
        mime_type: matched.mime_type,
    })
}
