use super::contracts::{AudioFormat, VoiceError};

/// Maximum accepted WAV upload size (10 MiB) to prevent memory exhaustion.
pub const MAX_VOICE_AUDIO_UPLOAD_BYTES: usize = 10 * 1024 * 1024;

/// Maximum accepted audio duration for standalone STT/KWS tests (30 seconds at 16 kHz).
pub const MAX_VOICE_AUDIO_SAMPLES_16K: usize = 16_000 * 30;

/// Converts interleaved signed 16-bit PCM of arbitrary sample rate (`8_000..=96_000` Hz)
/// and channel count (`1` or `2`) into the canonical 16 kHz mono PCM format.
pub fn convert_pcm_to_16k_mono(
    samples: &[i16],
    src_rate_hz: u32,
    src_channels: u16,
) -> Result<Vec<i16>, VoiceError> {
    if !(8_000..=96_000).contains(&src_rate_hz) {
        return Err(VoiceError::recoverable(
            "audio_convert",
            format!("Taxa de amostragem não suportada: {src_rate_hz} Hz (use 8000–96000 Hz)"),
        ));
    }
    if src_channels != 1 && src_channels != 2 {
        return Err(VoiceError::recoverable(
            "audio_convert",
            format!("Número de canais não suportado: {src_channels} (use mono ou estéreo)"),
        ));
    }
    if samples.is_empty() {
        return Ok(Vec::new());
    }

    let mono: Vec<i16> = if src_channels == 1 {
        samples.to_vec()
    } else {
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|lr| {
                let sum = i32::from(lr[0]) + i32::from(lr[1]);
                #[allow(clippy::cast_possible_truncation)]
                ((sum / 2) as i16)
            })
            .collect()
    };

    if src_rate_hz == AudioFormat::CANONICAL_VOICE_16K_MONO.sample_rate_hz {
        if mono.len() > MAX_VOICE_AUDIO_SAMPLES_16K {
            return Err(VoiceError::recoverable(
                "audio_convert",
                "Áudio excede a duração máxima permitida de 30 segundos",
            ));
        }
        return Ok(mono);
    }

    let target_rate = f64::from(AudioFormat::CANONICAL_VOICE_16K_MONO.sample_rate_hz);
    let src_rate = f64::from(src_rate_hz);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let out_len = ((mono.len() as f64) * target_rate / src_rate).round() as usize;
    if out_len > MAX_VOICE_AUDIO_SAMPLES_16K {
        return Err(VoiceError::recoverable(
            "audio_convert",
            "Áudio excede a duração máxima permitida de 30 segundos",
        ));
    }
    if out_len == 0 || mono.len() == 1 {
        return Ok(mono);
    }

    let mut out = Vec::with_capacity(out_len);
    let ratio = src_rate / target_rate;
    let last_idx = mono.len() - 1;
    for i in 0..out_len {
        #[allow(clippy::cast_precision_loss)]
        let src_pos = (i as f64) * ratio;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let idx0 = (src_pos.floor() as usize).min(last_idx);
        let idx1 = (idx0 + 1).min(last_idx);
        #[allow(clippy::cast_precision_loss)]
        let frac = src_pos - (idx0 as f64);
        let s0 = f64::from(mono[idx0]);
        let s1 = f64::from(mono[idx1]);
        let interp = (s0 + (s1 - s0) * frac).clamp(f64::from(i16::MIN), f64::from(i16::MAX));
        #[allow(clippy::cast_possible_truncation)]
        out.push(interp.round() as i16);
    }
    Ok(out)
}

/// Parses standard RIFF/WAVE PCM (8/16/24/32 bit) or IEEE float32 and converts to
/// canonical 16 kHz mono signed 16-bit PCM. Rejects malformed headers, unsupported encodings, and
/// oversized files (> 10 MiB or > 30 s).
pub fn parse_wav_to_canonical_16k_mono(
    bytes: &[u8],
) -> Result<(Vec<i16>, AudioFormat), VoiceError> {
    if bytes.len() > MAX_VOICE_AUDIO_UPLOAD_BYTES {
        return Err(VoiceError::recoverable(
            "audio_convert",
            format!(
                "Arquivo WAV excede o limite de {} MiB",
                MAX_VOICE_AUDIO_UPLOAD_BYTES / (1024 * 1024)
            ),
        ));
    }
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(VoiceError::recoverable(
            "audio_convert",
            "Arquivo inválido: cabeçalho RIFF/WAVE ausente",
        ));
    }

    let mut offset = 12usize;
    let mut fmt_info: Option<(u16, u16, u32, u16)> = None;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let payload_start = offset + 8;
        let payload_end = payload_start.saturating_add(chunk_size);
        if payload_end > bytes.len() {
            return Err(VoiceError::recoverable(
                "audio_convert",
                "Arquivo WAV truncado: chunk incompleto",
            ));
        }
        let payload = &bytes[payload_start..payload_end];

        if chunk_id == b"fmt " && payload.len() >= 16 {
            let audio_format = u16::from_le_bytes([payload[0], payload[1]]);
            let channels = u16::from_le_bytes([payload[2], payload[3]]);
            let sample_rate = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let bits_per_sample = u16::from_le_bytes([payload[14], payload[15]]);
            fmt_info = Some((audio_format, channels, sample_rate, bits_per_sample));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        let padded_size = chunk_size + (chunk_size % 2);
        offset = payload_start.saturating_add(padded_size);
    }

    let (audio_format, channels, sample_rate, bits_per_sample) = fmt_info.ok_or_else(|| {
        VoiceError::recoverable("audio_convert", "Chunk 'fmt ' ausente no arquivo WAV")
    })?;
    let raw_data = data_slice.ok_or_else(|| {
        VoiceError::recoverable("audio_convert", "Chunk 'data' ausente no arquivo WAV")
    })?;
    let samples = decode_wav_samples(raw_data, audio_format, bits_per_sample, channels)?;

    let canonical = convert_pcm_to_16k_mono(&samples, sample_rate, channels)?;
    Ok((
        canonical,
        AudioFormat {
            sample_rate_hz: sample_rate,
            channels: u8::try_from(channels).unwrap_or(1),
            bits_per_sample: u8::try_from(bits_per_sample).unwrap_or(16),
        },
    ))
}

fn decode_wav_samples(
    data: &[u8],
    encoding: u16,
    bits: u16,
    channels: u16,
) -> Result<Vec<i16>, VoiceError> {
    if !((encoding == 1 && matches!(bits, 8 | 16 | 24 | 32)) || (encoding == 3 && bits == 32)) {
        return Err(VoiceError::recoverable(
            "audio_convert",
            format!(
                "Formato WAV não suportado (format={encoding}, bits={bits}). Use PCM 8/16/24/32 bits ou float32."
            ),
        ));
    }
    let width = usize::from(bits / 8);
    if !matches!(channels, 1 | 2) || !data.len().is_multiple_of(width * usize::from(channels)) {
        return Err(VoiceError::recoverable(
            "audio_convert",
            "WAV inválido: canais ou frames de áudio incompletos",
        ));
    }
    data.chunks_exact(width)
        .map(|sample| {
            if encoding == 3 {
                let value = f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
                if !value.is_finite() {
                    return Err(VoiceError::recoverable(
                        "audio_convert",
                        "WAV float32 contém valores de áudio inválidos",
                    ));
                }
                #[allow(clippy::cast_possible_truncation)]
                return Ok((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16);
            }
            Ok(match width {
                1 => (i16::from(sample[0]) - 128) * 256,
                2 => i16::from_le_bytes([sample[0], sample[1]]),
                3 => i16::from_le_bytes([sample[1], sample[2]]),
                _ => i16::from_le_bytes([sample[2], sample[3]]),
            })
        })
        .collect()
}
