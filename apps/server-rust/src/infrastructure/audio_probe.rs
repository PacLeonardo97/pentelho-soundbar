use std::path::Path;

use serde::Deserialize;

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

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_name: Option<String>,
    codec_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    format_name: Option<String>,
    duration: Option<String>,
}

pub async fn inspect_audio(path: &Path, max_duration_seconds: u32) -> AppResult<AudioFileInfo> {
    let metadata = super::streamforge_media::audio()?
        .probe(path, &streamforge_rs::CancellationToken::new())
        .await
        .map_err(super::streamforge_media::media_error)?;
    inspect_parsed_audio(
        &FfprobeOutput {
            streams: metadata
                .tracks
                .into_iter()
                .map(|track| FfprobeStream {
                    codec_name: track.codec,
                    codec_type: Some(track.kind),
                })
                .collect(),
            format: Some(FfprobeFormat {
                format_name: metadata.container,
                duration: metadata
                    .duration
                    .map(|duration| duration.as_secs_f64().to_string()),
            }),
        },
        max_duration_seconds,
    )
}

pub fn parse_ffprobe_audio(raw_json: &[u8], max_duration_seconds: u32) -> AppResult<AudioFileInfo> {
    let data: FfprobeOutput = serde_json::from_slice(raw_json)
        .map_err(|_| AppError::bad_request("Arquivo de áudio inválido"))?;
    inspect_parsed_audio(&data, max_duration_seconds)
}

fn inspect_parsed_audio(
    data: &FfprobeOutput,
    max_duration_seconds: u32,
) -> AppResult<AudioFileInfo> {
    let audio_streams: Vec<&FfprobeStream> = data
        .streams
        .iter()
        .filter(|s| s.codec_type.as_deref() == Some("audio"))
        .collect();
    let has_video = data
        .streams
        .iter()
        .any(|s| s.codec_type.as_deref() == Some("video"));

    if audio_streams.len() != 1 || has_video {
        return Err(AppError::bad_request(
            "O arquivo deve conter uma única faixa de áudio e nenhum vídeo",
        ));
    }

    let codec = audio_streams[0].codec_name.as_deref().unwrap_or("");
    let formats: Vec<&str> = data
        .format
        .as_ref()
        .and_then(|f| f.format_name.as_deref())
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

    let duration_secs = data
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(f64::NAN);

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
