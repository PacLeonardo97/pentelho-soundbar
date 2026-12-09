use std::collections::VecDeque;

use earshot::Detector;

/// Native frame size for Earshot 2.x neural VAD at 16 kHz mono (256 samples = 16 ms).
pub const VAD_FRAME_SAMPLES: usize = earshot::FRAME_SIZE;

/// Default probability threshold to enter an active speech segment (matches `earshot::SegmenterOptions`).
pub const DEFAULT_ATTACK_THRESHOLD: f32 = 0.6;

/// Default probability threshold to remain in an active speech segment (hysteresis).
pub const DEFAULT_DECAY_THRESHOLD: f32 = 0.5;

/// Default exponential moving average smoothing factor for frame probabilities.
pub const DEFAULT_SMOOTHING_FACTOR: f32 = 0.4;

/// Default number of 16 ms pre-roll frames (80 ms) prepended when speech onset is detected.
pub const DEFAULT_PREROLL_FRAMES: usize = 5;

/// Pure-Rust neural VAD wrapper powered by `earshot` 2.x (quantized 8-bit RNN with
/// runtime SIMD / ARM NEON acceleration) that segments incoming 16 kHz mono 16-bit PCM
/// streams (including 20 ms `TeamSpeak` frames) into discrete speech utterances.
pub struct WebRtcVadSegmenter {
    vad: Box<Detector>,
    pending_samples: Vec<i16>,
    preroll: VecDeque<[i16; VAD_FRAME_SAMPLES]>,
    preroll_frames: usize,
    smoothed_prob: f32,
    smoothing_factor: f32,
    attack_threshold: f32,
    decay_threshold: f32,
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
        // 32 trailing silence frames = 512 ms; 375 frames = 6.0 s max continuous speech;
        // 4 min speech frames = 64 ms.
        Self::new(
            DEFAULT_ATTACK_THRESHOLD,
            DEFAULT_DECAY_THRESHOLD,
            32,
            375,
            4,
        )
    }
}

impl WebRtcVadSegmenter {
    /// Creates a new Earshot 2.x neural VAD utterance segmenter for 16 kHz mono PCM.
    ///
    /// - `attack_threshold`: smoothed speech probability in `(0.0, 1.0)` required to start speech.
    /// - `decay_threshold`: smoothed speech probability in `(0.0, 1.0)` required to continue speech.
    /// - `max_silence_frames`: trailing silence frames (16 ms each) before finalizing an utterance.
    /// - `max_utterance_frames`: hard cap on utterance length (e.g., 375 = 6 seconds) to bound RAM.
    /// - `min_speech_frames`: minimum speech frames required to emit an utterance.
    #[must_use]
    pub fn new(
        attack_threshold: f32,
        decay_threshold: f32,
        max_silence_frames: usize,
        max_utterance_frames: usize,
        min_speech_frames: usize,
    ) -> Self {
        let attack = attack_threshold.clamp(0.05, 0.99);
        let decay = decay_threshold.clamp(0.05, attack);
        Self {
            vad: Detector::default_boxed(),
            pending_samples: Vec::with_capacity(VAD_FRAME_SAMPLES * 2),
            preroll: VecDeque::with_capacity(DEFAULT_PREROLL_FRAMES + 1),
            preroll_frames: DEFAULT_PREROLL_FRAMES,
            smoothed_prob: 0.0,
            smoothing_factor: DEFAULT_SMOOTHING_FACTOR,
            attack_threshold: attack,
            decay_threshold: decay,
            active_speech: false,
            silence_frames: 0,
            max_silence_frames: max_silence_frames.max(1),
            max_utterance_frames: max_utterance_frames.max(10),
            min_speech_frames: min_speech_frames.max(1),
            speech_frames: 0,
            buffer: Vec::new(),
        }
    }

    /// Evaluates a single 16 kHz 16 ms PCM frame (256 samples) and returns its raw voice
    /// probability in `[0.0, 1.0]`. Returns `0.0` if the slice length does not match
    /// [`VAD_FRAME_SAMPLES`].
    pub fn predict_frame_probability(&mut self, frame_16ms: &[i16]) -> f32 {
        if frame_16ms.len() != VAD_FRAME_SAMPLES {
            return 0.0;
        }
        self.vad.predict(frame_16ms).as_f32()
    }

    /// Evaluates a single 16 kHz 16 ms PCM frame (256 samples) using the neural VAD
    /// with hysteresis thresholds.
    pub fn is_speech_frame(&mut self, frame_16ms: &[i16]) -> bool {
        if frame_16ms.len() != VAD_FRAME_SAMPLES {
            return false;
        }
        let raw_prob = self.vad.predict(frame_16ms).as_f32();
        self.smoothed_prob =
            self.smoothing_factor * raw_prob + (1.0 - self.smoothing_factor) * self.smoothed_prob;
        let threshold = if self.active_speech {
            self.decay_threshold
        } else {
            self.attack_threshold
        };
        self.smoothed_prob >= threshold
    }

    /// Feeds an arbitrary-length 16 kHz mono PCM chunk (e.g. 20 ms / 320-sample `TeamSpeak`
    /// frames) and re-frames losslessly into 16 ms (256-sample) `earshot` frames.
    /// Returns completed speech utterances.
    pub fn push_pcm(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut completed = Vec::new();
        if samples.is_empty() {
            return completed;
        }

        self.pending_samples.extend_from_slice(samples);
        let full_frames = self.pending_samples.len() / VAD_FRAME_SAMPLES;
        if full_frames == 0 {
            return completed;
        }

        let consumed = full_frames * VAD_FRAME_SAMPLES;
        let mut offset = 0usize;
        while offset < consumed {
            let mut frame = [0i16; VAD_FRAME_SAMPLES];
            frame.copy_from_slice(&self.pending_samples[offset..offset + VAD_FRAME_SAMPLES]);
            offset += VAD_FRAME_SAMPLES;

            let is_speech = self.is_speech_frame(&frame);
            if is_speech {
                if !self.active_speech {
                    self.active_speech = true;
                    for pre in self.preroll.drain(..) {
                        self.buffer.extend_from_slice(&pre);
                    }
                }
                self.silence_frames = 0;
                self.speech_frames = self.speech_frames.saturating_add(1);
                self.buffer.extend_from_slice(&frame);
            } else if self.active_speech {
                self.silence_frames = self.silence_frames.saturating_add(1);
                self.buffer.extend_from_slice(&frame);
                if self.silence_frames >= self.max_silence_frames {
                    if let Some(utt) = self.finalize_utterance() {
                        completed.push(utt);
                    }
                    continue;
                }
            } else if self.preroll_frames > 0 {
                if self.preroll.len() >= self.preroll_frames {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(frame);
            }

            if self.active_speech
                && self.buffer.len() >= self.max_utterance_frames * VAD_FRAME_SAMPLES
                && let Some(utt) = self.finalize_utterance()
            {
                completed.push(utt);
            }
        }

        self.pending_samples.drain(..consumed);
        completed
    }

    /// Flushes any buffered speech segment (e.g., when `TeamSpeak` signals speaker stop).
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        if self.active_speech && !self.pending_samples.is_empty() {
            self.buffer.extend_from_slice(&self.pending_samples);
        }
        self.pending_samples.clear();
        self.finalize_utterance()
    }

    pub fn reset(&mut self) {
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.smoothed_prob = 0.0;
        self.buffer.clear();
        self.pending_samples.clear();
        self.preroll.clear();
        self.vad.reset();
    }

    fn finalize_utterance(&mut self) -> Option<Vec<i16>> {
        let valid = self.active_speech && self.speech_frames >= self.min_speech_frames;
        let audio = std::mem::take(&mut self.buffer);
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.preroll.clear();
        if valid { Some(audio) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::voice::ports::{VOICE_FRAME_SAMPLES_20MS, VOICE_SAMPLE_RATE_HZ};
    use std::f64::consts::PI;

    /// Generates a formant-modulated speech-like waveform at 16 kHz mono:
    /// glottal pulse train (F0 sweeping 120–160 Hz) filtered with vocal formants
    /// (F1 ~ 650 Hz, F2 ~ 1400 Hz, F3 ~ 2600 Hz) and syllabic 4 Hz amplitude envelope.
    fn synthesize_speech_like_pcm(duration_ms: usize) -> Vec<i16> {
        let total = (VOICE_SAMPLE_RATE_HZ as usize * duration_ms) / 1000;
        let mut out = Vec::with_capacity(total);
        let mut phase_f0 = 0.0f64;
        for i in 0..total {
            let i_u32 = u32::try_from(i).expect("fits u32");
            let t = f64::from(i_u32) / f64::from(VOICE_SAMPLE_RATE_HZ);
            // Syllabic envelope (~3.5 Hz) with natural pauses between syllables
            let env = (0.5 + 0.5 * (2.0 * PI * 3.5 * t).sin()).powf(0.6);
            // Intonation pitch contour (125..155 Hz)
            let f0 = 140.0 + 15.0 * (2.0 * PI * 1.2 * t).sin();
            phase_f0 += 2.0 * PI * f0 / f64::from(VOICE_SAMPLE_RATE_HZ);
            // Rich harmonic glottal source + vocal formant emphasis
            let mut sample = 0.0f64;
            for h in 1..=14 {
                let hf = f0 * f64::from(h);
                let f1 = (-((hf - 650.0) / 180.0).powi(2)).exp();
                let f2 = 0.7 * (-((hf - 1450.0) / 260.0).powi(2)).exp();
                let f3 = 0.35 * (-((hf - 2550.0) / 320.0).powi(2)).exp();
                let weight = 0.15 + f1 + f2 + f3;
                sample += weight * (phase_f0 * f64::from(h)).sin();
            }
            let scaled = (sample * env * 2200.0).clamp(-28000.0, 28000.0);
            #[allow(clippy::cast_possible_truncation)]
            out.push(scaled.round() as i16);
        }
        out
    }

    /// Generates low-level broadband stationary background noise (simulating mic/fan hiss).
    fn synthesize_low_noise_pcm(samples: usize) -> Vec<i16> {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut out = Vec::with_capacity(samples);
        for _ in 0..samples {
            // Deterministic xorshift64* PRNG
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let val = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
            // Amplitude in [-120, 120] (~ -48 dBFS background noise floor)
            let n = ((val >> 48) as i32 % 241) - 120;
            #[allow(clippy::cast_possible_truncation)]
            out.push(n as i16);
        }
        out
    }

    #[test]
    fn silence_never_triggers_speech_segment() {
        let mut vad = WebRtcVadSegmenter::default();
        let silence = vec![0i16; VOICE_FRAME_SAMPLES_20MS * 100]; // 2 seconds of 20 ms chunks
        let segments = vad.push_pcm(&silence);
        assert_eq!(segments.len(), 0);
        assert!(vad.flush().is_none());
    }

    #[test]
    fn stationary_background_noise_is_rejected() {
        let mut vad = WebRtcVadSegmenter::default();
        let noise = synthesize_low_noise_pcm(VOICE_FRAME_SAMPLES_20MS * 100); // 2 seconds
        let segments = vad.push_pcm(&noise);
        assert!(
            segments.is_empty(),
            "stationary low-level background noise must not trigger VAD"
        );
        assert!(vad.flush().is_none());
    }

    #[test]
    fn reframes_20ms_teamspeak_chunks_losslessly_and_segments_speech() {
        let mut vad = WebRtcVadSegmenter::default();
        let mut stream = synthesize_speech_like_pcm(800);
        // Append 1.0 s of trailing silence so the utterance finalizes cleanly
        stream.resize(stream.len() + VOICE_SAMPLE_RATE_HZ as usize, 0);

        let mut segments = Vec::new();
        // Feed in 20 ms TeamSpeak chunks (320 samples, not divisible by 256)
        for chunk in stream.chunks(VOICE_FRAME_SAMPLES_20MS) {
            segments.extend(vad.push_pcm(chunk));
        }
        if let Some(tail) = vad.flush() {
            segments.push(tail);
        }

        assert!(
            !segments.is_empty(),
            "formant-modulated speech followed by silence must emit at least 1 segment"
        );
        assert!(
            segments[0].len() >= VAD_FRAME_SAMPLES * 4,
            "emitted segment must contain speech frames"
        );
    }

    #[test]
    fn prolonged_session_bounds_memory_and_maintains_realtime_speed() {
        let mut vad = WebRtcVadSegmenter::default();
        // Simulate 30 seconds of alternating speech (2 s) and silence (1 s) in 20 ms chunks.
        let speech_2s = synthesize_speech_like_pcm(2000);
        let silence_1s = vec![0i16; VOICE_SAMPLE_RATE_HZ as usize];
        let start = std::time::Instant::now();
        let mut total_segments = 0usize;
        let max_allowed_samples = 375 * VAD_FRAME_SAMPLES + VOICE_FRAME_SAMPLES_20MS;

        for _ in 0..10 {
            for chunk in speech_2s.chunks(VOICE_FRAME_SAMPLES_20MS) {
                for seg in vad.push_pcm(chunk) {
                    assert!(
                        seg.len() <= max_allowed_samples,
                        "utterance exceeded hard memory cap: {}",
                        seg.len()
                    );
                    total_segments += 1;
                }
            }
            for chunk in silence_1s.chunks(VOICE_FRAME_SAMPLES_20MS) {
                for seg in vad.push_pcm(chunk) {
                    assert!(
                        seg.len() <= max_allowed_samples,
                        "utterance exceeded hard memory cap: {}",
                        seg.len()
                    );
                    total_segments += 1;
                }
            }
        }
        let elapsed = start.elapsed();

        assert!(
            total_segments >= 5,
            "prolonged 30 s session should detect repeated utterances, got {total_segments}"
        );
        // 30 seconds of audio must process far faster than real time (< 5 s even in debug builds)
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "Earshot 2.0 VAD exceeded latency budget for 30 s audio: {elapsed:?}"
        );
        // Pending carryover buffer must remain strictly < 1 frame (256 samples)
        assert!(vad.pending_samples.len() < VAD_FRAME_SAMPLES);
    }
}
