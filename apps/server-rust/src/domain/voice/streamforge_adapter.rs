use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use streamforge_rs::core::CancellationToken;
use streamforge_rs::ffmpeg::opus_decode::{OpusDecodeConfig, OpusPacketDecoder};
use streamforge_rs::ffmpeg::opus_stream::{Config as OpusStreamConfig, FrameDuration};
use streamforge_rs::ffmpeg::{Config as FfmpegConfig, Ffmpeg};

use crate::app::AppState;
use crate::domain::audio::clock::AudioFrameClock;
use crate::domain::audio::playback::PlaybackManager;
use crate::domain::voice::engine::{AudioInputPort, AudioOutputPort};
use crate::domain::voice::ports::{RawTeamspeakVoicePacket, VoiceAudioDecoder};
use crate::infrastructure::teamspeak::client::TeamSpeakManager;
use crate::shared::error::{AppError, AppResult};

/// Explicit infrastructure adapter exposing `TeamSpeak` behind the pure-domain
/// [`AudioInputPort`] and [`AudioOutputPort`] traits.
#[derive(Clone)]
pub struct TeamSpeakAudioPort {
    teamspeak: TeamSpeakManager,
}

impl TeamSpeakAudioPort {
    #[must_use]
    pub const fn new(teamspeak: TeamSpeakManager) -> Self {
        Self { teamspeak }
    }
}

impl AudioInputPort for TeamSpeakAudioPort {
    fn source_kind(&self) -> &'static str {
        "teamspeak"
    }

    fn is_connected(&self) -> bool {
        self.teamspeak.status().connected
    }
}

impl AudioOutputPort for TeamSpeakAudioPort {
    fn sink_kind(&self) -> &'static str {
        "teamspeak"
    }

    fn is_ready(&self) -> bool {
        self.teamspeak.status().connected
    }
}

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
    reset_at: Mutex<Option<Instant>>,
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
            reset_at: Mutex::new(None),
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

        let Some(input_channels) = teamspeak_input_channels(packet.codec) else {
            return Ok(None);
        };

        let epoch;
        let should_flush = {
            let mut map = self
                .decoders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            epoch = self.reset_cutoff();
            if epoch.is_some_and(|cutoff| packet.received_at < cutoff) {
                return Ok(None);
            }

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
            if self.reset_cutoff() != epoch {
                return Ok(None);
            }
            map.remove(&packet.client_id)
        };
        let Some(ref mut decoder) = taken else {
            return Ok(None);
        };

        let cancel = CancellationToken::new();
        let pcm_result = decoder.flush_to_pcm(ffmpeg, &cancel).await;
        if self.reset_cutoff() != epoch {
            return Ok(None);
        }

        if let Some(dec) = taken {
            let mut map = self
                .decoders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.reset_cutoff() != epoch {
                return Ok(None);
            }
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
    fn reset(&self) {
        let mut decoders = self
            .decoders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *self
            .reset_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
        decoders.clear();
    }
    fn reset_cutoff(&self) -> Option<Instant> {
        *self
            .reset_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn ingest_packet<'a>(
        &'a self,
        packet: &'a RawTeamspeakVoicePacket,
    ) -> crate::domain::voice::ports::DecodePacketFuture<'a> {
        Box::pin(Self::ingest_packet(self, packet))
    }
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

static BOT_SPEAKING: AtomicBool = AtomicBool::new(false);

/// Returns `true` while the bot is actively streaming TTS audio into `TeamSpeak`,
/// allowing the voice listener to discard echo frames and prevent self-triggering.
#[must_use]
pub fn is_bot_speaking() -> bool {
    BOT_SPEAKING.load(Ordering::Acquire)
}

struct BotSpeakingGuard;

impl BotSpeakingGuard {
    fn enter() -> Self {
        BOT_SPEAKING.store(true, Ordering::Release);
        Self
    }
}

impl Drop for BotSpeakingGuard {
    fn drop(&mut self) {
        BOT_SPEAKING.store(false, Ordering::Release);
    }
}

/// Serializes outbound TTS voice streams so concurrent wake-word prompts never
/// interleave Opus frames on the bot's single `TeamSpeak` voice stream.
fn tts_playback_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// RAII guard that pauses active music/soundboard playback while TTS is speaking
/// on `TeamSpeak` and resumes it on drop if (and only if) this guard paused it.
struct PlaybackPauseGuard {
    playback: PlaybackManager,
    resumed_by_guard: bool,
}

impl PlaybackPauseGuard {
    fn pause_if_playing(playback: &PlaybackManager) -> Self {
        let status = playback.status();
        let should_pause = status.current.is_some() && !status.paused;
        if should_pause {
            let _ = playback.pause();
        }
        Self {
            playback: playback.clone(),
            resumed_by_guard: should_pause,
        }
    }

    const fn paused_active_playback(&self) -> bool {
        self.resumed_by_guard
    }
}

impl Drop for PlaybackPauseGuard {
    fn drop(&mut self) {
        if self.resumed_by_guard {
            let _ = self.playback.resume();
        }
    }
}

/// Encodes a local TTS WAV file to 20 ms Opus packets via `streamforge-rs`
/// (`Ffmpeg::opus_stream`) and streams them paced by [`AudioFrameClock`] to `TeamSpeak`
/// without mutating the media queue or playback history.
///
/// Automatically pauses active music/soundboard playback while speaking so the bot's
/// single `TeamSpeak` Opus stream never interleaves music and TTS frames, then resumes
/// playback cleanly once the prompt finishes.
pub async fn play_tts_wav_to_teamspeak(
    state: &AppState,
    wav_path: &Path,
    volume: u8,
) -> AppResult<()> {
    if !state.teamspeak.status().connected {
        return Err(AppError::conflict(
            "Bot desconectado do TeamSpeak para reproduzir TTS",
        ));
    }

    let _tts_guard = tts_playback_lock().lock().await;
    let _speaking_guard = BotSpeakingGuard::enter();
    let pause_guard = PlaybackPauseGuard::pause_if_playing(&state.playback);
    if pause_guard.paused_active_playback() {
        // Let any in-flight 20 ms music/sound frame drain before sending the first TTS frame.
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    let ffmpeg = Ffmpeg::new(FfmpegConfig::default()).map_err(|err| {
        AppError::service_unavailable(format!("StreamForge FFmpeg indisponível para TTS: {err}"))
    })?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let cancel = CancellationToken::new();
    let cancel_encode = cancel.clone();
    let wav = wav_path.to_path_buf();
    let cfg = OpusStreamConfig {
        channels: 2,
        bit_rate: 96_000,
        frame_duration: FrameDuration::Ms20,
        threads: 1,
        seek: None,
        volume: f32::from(volume.min(100)) / 100.0,
        realtime: false,
    };

    let encode_task =
        tokio::spawn(async move { ffmpeg.opus_stream(&wav, cfg, &tx, &cancel_encode).await });

    let mut clock = AudioFrameClock::new();
    while let Some(packet) = rx.recv().await {
        clock.wait().await;
        if let Err(err) = state.teamspeak.send_voice_opus(packet.data).await {
            cancel.cancel();
            let _ = encode_task.await;
            return Err(err);
        }
    }

    let result = match encode_task.await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(err)) => Err(AppError::service_unavailable(format!(
            "Falha ao codificar TTS via StreamForge: {err}"
        ))),
        Err(err) => Err(AppError::internal(format!(
            "Falha na task de codificação TTS: {err}"
        ))),
    };

    if pause_guard.paused_active_playback() {
        // Brief gap before resuming music so the final TTS frame plays cleanly.
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    drop(pause_guard);
    result
}

fn teamspeak_input_channels(codec: u8) -> Option<u8> {
    match codec {
        TS_CODEC_OPUS_VOICE => Some(1),
        TS_CODEC_OPUS_MUSIC => Some(2),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::db::Database;

    #[test]
    fn pause_guard_leaves_idle_or_already_paused_playback_untouched() {
        let db = Database::open_in_memory().expect("db");
        let playback = PlaybackManager::new(db, 80, 80);

        // When nothing is playing, the guard must not pause or resume anything.
        {
            let guard = PlaybackPauseGuard::pause_if_playing(&playback);
            assert!(!guard.paused_active_playback());
            assert!(!playback.status().paused);
        }
        assert!(!playback.status().paused);

        // When already paused by the user, the guard must preserve the paused state on drop.
        let _ = playback.pause();
        {
            let guard = PlaybackPauseGuard::pause_if_playing(&playback);
            assert!(!guard.paused_active_playback());
            assert!(playback.status().paused);
        }
        assert!(playback.status().paused);
    }
}
