use std::collections::HashMap;
use std::sync::Mutex;

use streamforge_rs::core::CancellationToken;
use streamforge_rs::ffmpeg::opus_decode::{OpusDecodeConfig, OpusPacketDecoder};
use streamforge_rs::ffmpeg::{Config as FfmpegConfig, Ffmpeg};

use crate::domain::voice::ports::{RawTeamspeakVoicePacket, VoiceAudioDecoder};
use crate::shared::error::{AppError, AppResult};

/// `TeamSpeak` 3 / 6 Opus Voice (mono 48 kHz) codec ID.
pub const TS_CODEC_OPUS_VOICE: u8 = 4;
/// `TeamSpeak` 3 / 6 Opus Music (stereo 48 kHz) codec ID.
pub const TS_CODEC_OPUS_MUSIC: u8 = 5;
/// Flush buffered packets after this many 20 ms Opus frames (300 ms) to keep latency low.
const FLUSH_BATCH_PACKETS: usize = 15;
/// Maximum concurrent speaker decode buffers retained in memory.
const MAX_ACTIVE_SPEAKERS: usize = 16;

/// Production `VoiceAudioDecoder` backed by `streamforge-rs`'s bounded
/// [`OpusPacketDecoder`] (D.3.A2). Maintains independent per-speaker stream state
/// and decodes `TeamSpeak` raw Opus packets into 16 kHz mono signed 16-bit PCM.
pub struct StreamforgeVoiceAudioDecoder {
    ffmpeg: Option<Ffmpeg>,
    decoders: Mutex<HashMap<u16, OpusPacketDecoder>>,
}

impl Default for StreamforgeVoiceAudioDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamforgeVoiceAudioDecoder {
    #[must_use]
    pub fn new() -> Self {
        let ffmpeg = Ffmpeg::new(FfmpegConfig::default()).ok();
        Self {
            ffmpeg,
            decoders: Mutex::new(HashMap::new()),
        }
    }

    /// Buffers a raw `TeamSpeak` `PT_VOICE` packet for `packet.client_id` and decodes to
    /// 16 kHz mono s16le PCM when an end-of-speech marker (empty payload) arrives or
    /// the per-speaker batch reaches [`FLUSH_BATCH_PACKETS`].
    pub async fn ingest_packet(
        &self,
        packet: &RawTeamspeakVoicePacket,
    ) -> AppResult<Option<Vec<i16>>> {
        let Some(ref ffmpeg) = self.ffmpeg else {
            return Err(AppError::service_unavailable(
                "StreamForge FFmpeg indisponível para decodificação de voz",
            ));
        };

        let input_channels = match packet.codec {
            TS_CODEC_OPUS_VOICE => 1,
            TS_CODEC_OPUS_MUSIC => 2,
            _ => return Ok(None),
        };

        let should_flush = {
            let mut map = self
                .decoders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            if !map.contains_key(&packet.client_id) && map.len() >= MAX_ACTIVE_SPEAKERS {
                // Evict an idle speaker slot to preserve strict memory bounds.
                if let Some(&evict_id) = map
                    .iter()
                    .find_map(|(id, dec)| (dec.buffered_len() == 0).then_some(id))
                {
                    map.remove(&evict_id);
                } else {
                    return Ok(None);
                }
            }

            let decoder = map.entry(packet.client_id).or_insert_with(|| {
                OpusPacketDecoder::new(OpusDecodeConfig {
                    input_channels,
                    output_sample_rate: 16_000,
                    output_channels: 1,
                    frame_duration_ms: 20,
                    ..OpusDecodeConfig::default()
                })
                .expect("valid default OpusDecodeConfig")
            });

            if decoder.config().input_channels != input_channels {
                *decoder = OpusPacketDecoder::new(OpusDecodeConfig {
                    input_channels,
                    output_sample_rate: 16_000,
                    output_channels: 1,
                    frame_duration_ms: 20,
                    ..OpusDecodeConfig::default()
                })
                .expect("valid OpusDecodeConfig");
            }

            if packet.opus_payload.is_empty() {
                decoder.buffered_len() > 0
            } else {
                if decoder.push_packet(&packet.opus_payload).is_err() {
                    decoder.reset();
                    return Ok(None);
                }
                decoder.buffered_len() >= FLUSH_BATCH_PACKETS
            }
        };

        if !should_flush {
            return Ok(None);
        }

        // Take ownership of the speaker's decoder briefly to flush asynchronously without holding the mutex.
        let mut taken = {
            let mut map = self
                .decoders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.remove(&packet.client_id)
        };
        let Some(ref mut decoder) = taken else {
            return Ok(None);
        };

        let cancel = CancellationToken::new();
        let pcm_result = decoder.flush_to_pcm(ffmpeg, &cancel).await;

        if let Some(dec) = taken {
            let mut map = self
                .decoders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if map.len() < MAX_ACTIVE_SPEAKERS {
                map.insert(packet.client_id, dec);
            }
        }

        match pcm_result {
            Ok(samples) if !samples.is_empty() => Ok(Some(samples)),
            Ok(_) => Ok(None),
            Err(err) => Err(AppError::service_unavailable(format!(
                "Falha ao decodificar Opus via StreamForge: {err}"
            ))),
        }
    }
}

impl VoiceAudioDecoder for StreamforgeVoiceAudioDecoder {
    fn decode_to_16k_mono(&self, _packet: &RawTeamspeakVoicePacket) -> AppResult<Option<Vec<i16>>> {
        Err(AppError::internal(
            "Use StreamforgeVoiceAudioDecoder::ingest_packet em contexto assíncrono",
        ))
    }

    fn is_available(&self) -> bool {
        self.ffmpeg.is_some()
    }

    fn unavailable_reason(&self) -> Option<String> {
        if self.ffmpeg.is_some() {
            None
        } else {
            Some("Pool FFmpeg do StreamForge indisponível para decodificação Opus->PCM".to_owned())
        }
    }
}
