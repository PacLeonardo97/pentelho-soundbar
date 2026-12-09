use earshot::{VoiceActivityDetector, VoiceActivityProfile};

use crate::domain::voice::ports::VOICE_FRAME_SAMPLES_20MS;

/// Pure-Rust WebRTC VAD wrapper (ARM64 / Raspberry Pi 5 compatible) that segments
/// incoming 16 kHz mono 16-bit PCM frames into discrete speech utterances.
pub struct WebRtcVadSegmenter {
    vad: VoiceActivityDetector,
    active_speech: bool,
    silence_frames: usize,
    max_silence_frames: usize,
    max_utterance_frames: usize,
    min_speech_frames: usize,
    speech_frames: usize,
    buffer: Vec<i16>,
}

impl Default for WebRtcVadSegmenter {
    fn default() -> Self {
        // 45 trailing silence frames = 900 ms (avoids cutting natural pauses between
        // command prefix and song/artist name), 500 frames = 10 s max continuous speech.
        Self::new(VoiceActivityProfile::LBR, 45, 500, 3)
    }
}

impl WebRtcVadSegmenter {
    /// Creates a new WebRTC VAD utterance segmenter for 16 kHz 20 ms frames.
    ///
    /// - `profile`: WebRTC VAD aggressiveness (`Quality`, `LowBitrate`, `Aggressive`, `VeryAggressive`).
    /// - `max_silence_frames`: trailing silence frames (20 ms each) before finalizing an utterance.
    /// - `max_utterance_frames`: hard cap on utterance length (e.g., 250 = 5 seconds) to bound RAM.
    /// - `min_speech_frames`: minimum speech frames required to emit an utterance.
    #[must_use]
    pub fn new(
        profile: VoiceActivityProfile,
        max_silence_frames: usize,
        max_utterance_frames: usize,
        min_speech_frames: usize,
    ) -> Self {
        Self {
            vad: VoiceActivityDetector::new(profile),
            active_speech: false,
            silence_frames: 0,
            max_silence_frames: max_silence_frames.max(1),
            max_utterance_frames: max_utterance_frames.max(10),
            min_speech_frames: min_speech_frames.max(1),
            speech_frames: 0,
            buffer: Vec::new(),
        }
    }

    /// Evaluates a single 16 kHz 20 ms PCM frame (320 samples) using WebRTC VAD.
    pub fn is_speech_frame(&mut self, frame_20ms: &[i16]) -> bool {
        if frame_20ms.len() != VOICE_FRAME_SAMPLES_20MS {
            return false;
        }
        self.vad.predict_16khz(frame_20ms).unwrap_or(false)
    }

    /// Feeds a 16 kHz mono PCM chunk (split into 20 ms subframes).
    /// Returns `Some(utterance_pcm)` when a speech segment completes.
    pub fn push_pcm(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut completed = Vec::new();
        for frame in samples.as_chunks::<VOICE_FRAME_SAMPLES_20MS>().0 {
            let is_speech = self.is_speech_frame(frame);
            if is_speech {
                self.active_speech = true;
                self.silence_frames = 0;
                self.speech_frames = self.speech_frames.saturating_add(1);
                self.buffer.extend_from_slice(frame);
            } else if self.active_speech {
                self.silence_frames = self.silence_frames.saturating_add(1);
                self.buffer.extend_from_slice(frame);
                if self.silence_frames >= self.max_silence_frames {
                    if let Some(utt) = self.finalize_utterance() {
                        completed.push(utt);
                    }
                    continue;
                }
            }

            if self.active_speech
                && self.buffer.len() >= self.max_utterance_frames * VOICE_FRAME_SAMPLES_20MS
                && let Some(utt) = self.finalize_utterance()
            {
                completed.push(utt);
            }
        }
        completed
    }

    /// Flushes any buffered speech segment (e.g., when `TeamSpeak` signals speaker stop).
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        self.finalize_utterance()
    }

    pub fn reset(&mut self) {
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.buffer.clear();
        self.vad.reset();
    }

    fn finalize_utterance(&mut self) -> Option<Vec<i16>> {
        let valid = self.active_speech && self.speech_frames >= self.min_speech_frames;
        let audio = std::mem::take(&mut self.buffer);
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        if valid { Some(audio) } else { None }
    }
}
