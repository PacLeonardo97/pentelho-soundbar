use std::collections::VecDeque;
use std::time::Instant;

use earshot::Detector;

use crate::domain::voice::engine::{
    AudioFrame, AudioSource, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, VadProvider,
};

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

/// Hard upper bound on a single VAD utterance segment (1875 frames * 16 ms = 30 s) so
/// buffers can never grow unbounded or stay permanently open.
pub const MAX_ALLOWED_UTTERANCE_FRAMES: usize = 1875;

/// Validated configuration for [`EarshotVadSegmenter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EarshotVadConfig {
    pub attack_threshold: f32,
    pub decay_threshold: f32,
    pub smoothing_factor: f32,
    pub preroll_frames: usize,
    pub max_silence_frames: usize,
    pub max_utterance_frames: usize,
    pub min_speech_frames: usize,
}

impl Default for EarshotVadConfig {
    fn default() -> Self {
        // 32 trailing silence frames = 512 ms; 375 frames = 6.0 s max continuous speech;
        // 4 min speech frames = 64 ms; 5 pre-roll frames = 80 ms.
        Self {
            attack_threshold: DEFAULT_ATTACK_THRESHOLD,
            decay_threshold: DEFAULT_DECAY_THRESHOLD,
            smoothing_factor: DEFAULT_SMOOTHING_FACTOR,
            preroll_frames: DEFAULT_PREROLL_FRAMES,
            max_silence_frames: 32,
            max_utterance_frames: 375,
            min_speech_frames: 4,
        }
    }
}

impl EarshotVadConfig {
    /// Clamps all thresholds and frame counts into safe, bounded ranges.
    #[must_use]
    pub fn validated(self) -> Self {
        let attack = if self.attack_threshold.is_finite() {
            self.attack_threshold.clamp(0.05, 0.99)
        } else {
            DEFAULT_ATTACK_THRESHOLD
        };
        let decay = if self.decay_threshold.is_finite() {
            self.decay_threshold.clamp(0.05, attack)
        } else {
            DEFAULT_DECAY_THRESHOLD.min(attack)
        };
        let smoothing = if self.smoothing_factor.is_finite() {
            self.smoothing_factor.clamp(0.05, 1.0)
        } else {
            DEFAULT_SMOOTHING_FACTOR
        };
        let max_utterance_frames = self
            .max_utterance_frames
            .clamp(10, MAX_ALLOWED_UTTERANCE_FRAMES);
        let min_speech_frames = self.min_speech_frames.clamp(1, max_utterance_frames);
        Self {
            attack_threshold: attack,
            decay_threshold: decay,
            smoothing_factor: smoothing,
            preroll_frames: self.preroll_frames.min(32),
            max_silence_frames: self.max_silence_frames.clamp(1, 200),
            max_utterance_frames,
            min_speech_frames,
        }
    }
}

/// Pure-Rust neural VAD wrapper powered by `earshot` 2.x (quantized 8-bit RNN with
/// runtime SIMD / ARM NEON acceleration) that segments incoming 16 kHz mono 16-bit PCM
/// streams (including 20 ms `TeamSpeak` frames) into bounded speech utterances.
pub struct EarshotVadSegmenter {
    vad: Box<Detector>,
    config: EarshotVadConfig,
    pending_samples: Vec<i16>,
    preroll: VecDeque<[i16; VAD_FRAME_SAMPLES]>,
    smoothed_prob: f32,
    active_speech: bool,
    silence_frames: usize,
    speech_frames: usize,
    buffer: Vec<i16>,
    segment_started_at: Option<Instant>,
}

impl Default for EarshotVadSegmenter {
    fn default() -> Self {
        Self::from_config(EarshotVadConfig::default())
    }
}

impl EarshotVadSegmenter {
    /// Creates a new Earshot 2.x neural VAD utterance segmenter from validated config.
    #[must_use]
    pub fn from_config(config: EarshotVadConfig) -> Self {
        let cfg = config.validated();
        Self {
            vad: Detector::default_boxed(),
            config: cfg,
            pending_samples: Vec::with_capacity(VAD_FRAME_SAMPLES * 2),
            preroll: VecDeque::with_capacity(cfg.preroll_frames + 1),
            smoothed_prob: 0.0,
            active_speech: false,
            silence_frames: 0,
            speech_frames: 0,
            buffer: Vec::new(),
            segment_started_at: None,
        }
    }

    /// Creates a new Earshot 2.x neural VAD utterance segmenter for 16 kHz mono PCM.
    #[must_use]
    pub fn new(
        attack_threshold: f32,
        decay_threshold: f32,
        max_silence_frames: usize,
        max_utterance_frames: usize,
        min_speech_frames: usize,
    ) -> Self {
        Self::from_config(EarshotVadConfig {
            attack_threshold,
            decay_threshold,
            smoothing_factor: DEFAULT_SMOOTHING_FACTOR,
            preroll_frames: DEFAULT_PREROLL_FRAMES,
            max_silence_frames,
            max_utterance_frames,
            min_speech_frames,
        })
    }

    #[must_use]
    pub const fn config(&self) -> EarshotVadConfig {
        self.config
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
        self.smoothed_prob = self.config.smoothing_factor * raw_prob
            + (1.0 - self.config.smoothing_factor) * self.smoothed_prob;
        let threshold = if self.active_speech {
            self.config.decay_threshold
        } else {
            self.config.attack_threshold
        };
        self.smoothed_prob >= threshold
    }

    /// Feeds an arbitrary-length 16 kHz mono PCM chunk (e.g. 20 ms / 320-sample `TeamSpeak`
    /// frames) and re-frames losslessly into 16 ms (256-sample) `earshot` frames.
    /// Returns completed speech utterances.
    pub fn push_pcm(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        self.push_pcm_at(samples, None)
            .into_iter()
            .map(|(pcm, _)| pcm)
            .collect()
    }

    fn push_pcm_at(
        &mut self,
        samples: &[i16],
        captured_at: Option<Instant>,
    ) -> Vec<(Vec<i16>, Option<Instant>)> {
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
                    self.segment_started_at = captured_at;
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
                if self.silence_frames >= self.config.max_silence_frames {
                    if let Some(utt) = self.finalize_utterance_with_ts() {
                        completed.push(utt);
                    }
                    continue;
                }
            } else if self.config.preroll_frames > 0 {
                if self.preroll.len() >= self.config.preroll_frames {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(frame);
            }

            if self.active_speech
                && self.buffer.len() >= self.config.max_utterance_frames * VAD_FRAME_SAMPLES
                && let Some(utt) = self.finalize_utterance_with_ts()
            {
                completed.push(utt);
            }
        }

        self.pending_samples.drain(..consumed);
        completed
    }

    /// Flushes any buffered speech segment (e.g., when `TeamSpeak` signals speaker stop).
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        self.flush_with_ts().map(|(pcm, _)| pcm)
    }

    fn flush_with_ts(&mut self) -> Option<(Vec<i16>, Option<Instant>)> {
        if self.active_speech && !self.pending_samples.is_empty() {
            self.buffer.extend_from_slice(&self.pending_samples);
        }
        self.pending_samples.clear();
        self.finalize_utterance_with_ts()
    }

    pub fn reset(&mut self) {
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.smoothed_prob = 0.0;
        self.segment_started_at = None;
        self.buffer.clear();
        self.pending_samples.clear();
        self.preroll.clear();
        self.vad.reset();
    }

    fn finalize_utterance_with_ts(&mut self) -> Option<(Vec<i16>, Option<Instant>)> {
        let valid = self.active_speech && self.speech_frames >= self.config.min_speech_frames;
        let audio = std::mem::take(&mut self.buffer);
        let started_at = self.segment_started_at.take();
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.preroll.clear();
        if valid {
            Some((audio, started_at))
        } else {
            None
        }
    }
}

impl VadProvider for EarshotVadSegmenter {
    fn id(&self) -> &'static str {
        "earshot"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: true,
            supports_custom_models: false,
            commercial_opt_in: false,
            languages: vec!["multilingual".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        ProviderHealth {
            provider_id: "earshot".to_owned(),
            display_name: "Earshot 2.x Neural VAD".to_owned(),
            category: ProviderCategory::Vad,
            state: ProviderLifecycleState::Operational,
            capabilities: self.capabilities(),
            latency_ms: Some(1),
            detail: Some(
                "Pure-Rust 8-bit quantized RNN VAD (16 kHz / 256-sample frames)".to_owned(),
            ),
            last_error: None,
        }
    }

    fn push_frame(&mut self, frame: &AudioFrame) -> Vec<AudioFrame> {
        self.push_pcm_at(&frame.samples_i16, Some(frame.captured_at))
            .into_iter()
            .map(|(pcm, started_at)| {
                AudioFrame::canonical_16k(
                    frame.source.clone(),
                    started_at.unwrap_or(frame.captured_at),
                    pcm,
                )
            })
            .collect()
    }

    fn flush(&mut self, source: &AudioSource, captured_at: Instant) -> Option<AudioFrame> {
        self.flush_with_ts().map(|(pcm, started_at)| {
            AudioFrame::canonical_16k(source.clone(), started_at.unwrap_or(captured_at), pcm)
        })
    }

    fn reset(&mut self) {
        Self::reset(self);
    }
}

/// Ultra-lightweight pure-Rust adaptive energy/RMS VAD segmenter (alternative/fallback to
/// `EarshotVadSegmenter` with near-zero CPU footprint on Raspberry Pi 5).
pub struct EnergyVadSegmenter {
    rms_attack: f64,
    rms_decay: f64,
    max_silence_frames: usize,
    max_utterance_frames: usize,
    min_speech_frames: usize,
    pending_samples: Vec<i16>,
    active_speech: bool,
    silence_frames: usize,
    speech_frames: usize,
    buffer: Vec<i16>,
    segment_started_at: Option<Instant>,
}

impl Default for EnergyVadSegmenter {
    fn default() -> Self {
        Self {
            rms_attack: 550.0,
            rms_decay: 320.0,
            max_silence_frames: 32,
            max_utterance_frames: 375,
            min_speech_frames: 4,
            pending_samples: Vec::with_capacity(VAD_FRAME_SAMPLES * 2),
            active_speech: false,
            silence_frames: 0,
            speech_frames: 0,
            buffer: Vec::new(),
            segment_started_at: None,
        }
    }
}

impl EnergyVadSegmenter {
    #[allow(clippy::cast_precision_loss)]
    fn frame_rms(frame: &[i16]) -> f64 {
        let sum_sq: f64 = frame
            .iter()
            .map(|&s| {
                let v = f64::from(s);
                v * v
            })
            .sum();
        (sum_sq / frame.len().max(1) as f64).sqrt()
    }

    pub fn push_pcm(&mut self, samples: &[i16]) -> Vec<Vec<i16>> {
        let mut completed = Vec::new();
        self.pending_samples.extend_from_slice(samples);
        let mut offset = 0usize;
        while offset + VAD_FRAME_SAMPLES <= self.pending_samples.len() {
            let chunk = &self.pending_samples[offset..offset + VAD_FRAME_SAMPLES];
            offset += VAD_FRAME_SAMPLES;
            let rms = Self::frame_rms(chunk);
            let is_speech = if self.active_speech {
                rms >= self.rms_decay
            } else {
                rms >= self.rms_attack
            };
            if is_speech {
                self.active_speech = true;
                self.silence_frames = 0;
                self.speech_frames += 1;
                self.buffer.extend_from_slice(chunk);
            } else if self.active_speech {
                self.silence_frames += 1;
                self.buffer.extend_from_slice(chunk);
                if self.silence_frames >= self.max_silence_frames {
                    if self.speech_frames >= self.min_speech_frames {
                        completed.push(std::mem::take(&mut self.buffer));
                    } else {
                        self.buffer.clear();
                    }
                    self.active_speech = false;
                    self.silence_frames = 0;
                    self.speech_frames = 0;
                }
            }
            if self.active_speech
                && self.buffer.len() >= self.max_utterance_frames * VAD_FRAME_SAMPLES
            {
                completed.push(std::mem::take(&mut self.buffer));
                self.active_speech = false;
                self.silence_frames = 0;
                self.speech_frames = 0;
            }
        }
        if offset > 0 {
            self.pending_samples.drain(..offset);
        }
        completed
    }
}

impl VadProvider for EnergyVadSegmenter {
    fn id(&self) -> &'static str {
        "energy_vad"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: true,
            offline: true,
            supports_custom_models: false,
            commercial_opt_in: false,
            languages: vec!["multilingual".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        ProviderHealth {
            provider_id: "energy_vad".to_owned(),
            display_name: "Adaptive Energy/RMS VAD (Ultra-Low CPU)".to_owned(),
            category: ProviderCategory::Vad,
            state: ProviderLifecycleState::Operational,
            capabilities: self.capabilities(),
            latency_ms: Some(0),
            detail: Some("Pure-Rust RMS energy VAD fallback".to_owned()),
            last_error: None,
        }
    }

    fn push_frame(&mut self, frame: &AudioFrame) -> Vec<AudioFrame> {
        if self.segment_started_at.is_none() {
            self.segment_started_at = Some(frame.captured_at);
        }
        let segments = self.push_pcm(&frame.samples_i16);
        let started_at = if segments.is_empty() {
            frame.captured_at
        } else {
            self.segment_started_at.take().unwrap_or(frame.captured_at)
        };
        segments
            .into_iter()
            .map(|samples| AudioFrame::canonical_16k(frame.source.clone(), started_at, samples))
            .collect()
    }

    fn flush(&mut self, source: &AudioSource, now: Instant) -> Option<AudioFrame> {
        let started_at = self.segment_started_at.take().unwrap_or(now);
        self.pending_samples.clear();
        if self.active_speech && self.speech_frames >= self.min_speech_frames {
            self.active_speech = false;
            self.silence_frames = 0;
            self.speech_frames = 0;
            let samples = std::mem::take(&mut self.buffer);
            return Some(AudioFrame::canonical_16k(
                source.clone(),
                started_at,
                samples,
            ));
        }
        self.reset();
        None
    }

    fn reset(&mut self) {
        self.pending_samples.clear();
        self.active_speech = false;
        self.silence_frames = 0;
        self.speech_frames = 0;
        self.buffer.clear();
        self.segment_started_at = None;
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
            let env = (0.5 + 0.5 * (2.0 * PI * 3.5 * t).sin()).powf(0.6);
            let f0 = 140.0 + 15.0 * (2.0 * PI * 1.2 * t).sin();
            phase_f0 += 2.0 * PI * f0 / f64::from(VOICE_SAMPLE_RATE_HZ);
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
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let val = state.wrapping_mul(0x2545_f491_4f6c_dd1d);
            let n = ((val >> 48) as i32 % 241) - 120;
            #[allow(clippy::cast_possible_truncation)]
            out.push(n as i16);
        }
        out
    }

    #[test]
    fn silence_never_triggers_speech_segment() {
        let mut vad = EarshotVadSegmenter::default();
        let silence = vec![0i16; VOICE_FRAME_SAMPLES_20MS * 100];
        let segments = vad.push_pcm(&silence);
        assert_eq!(segments.len(), 0);
        assert!(vad.flush().is_none());
    }

    #[test]
    fn stationary_background_noise_is_rejected() {
        let mut vad = EarshotVadSegmenter::default();
        let noise = synthesize_low_noise_pcm(VOICE_FRAME_SAMPLES_20MS * 100);
        let segments = vad.push_pcm(&noise);
        assert!(
            segments.is_empty(),
            "stationary low-level background noise must not trigger VAD"
        );
        assert!(vad.flush().is_none());
    }

    #[test]
    fn reframes_20ms_teamspeak_chunks_losslessly_and_segments_speech() {
        let mut vad = EarshotVadSegmenter::default();
        let mut stream = synthesize_speech_like_pcm(800);
        stream.resize(stream.len() + VOICE_SAMPLE_RATE_HZ as usize, 0);

        let mut segments = Vec::new();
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
    fn validates_extreme_config_values_and_prevents_unbounded_buffers() {
        let cfg = EarshotVadConfig {
            attack_threshold: f32::NAN,
            decay_threshold: 5.0,
            smoothing_factor: -1.0,
            preroll_frames: 1000,
            max_silence_frames: 0,
            max_utterance_frames: 999_999,
            min_speech_frames: 0,
        }
        .validated();

        assert!((cfg.attack_threshold - DEFAULT_ATTACK_THRESHOLD).abs() < f32::EPSILON);
        assert!(cfg.decay_threshold <= cfg.attack_threshold);
        assert!(cfg.smoothing_factor >= 0.05);
        assert!(cfg.preroll_frames <= 32);
        assert_eq!(cfg.max_silence_frames, 1);
        assert_eq!(cfg.max_utterance_frames, MAX_ALLOWED_UTTERANCE_FRAMES);
        assert_eq!(cfg.min_speech_frames, 1);
    }

    #[test]
    fn handles_incomplete_frames_packet_loss_and_short_bursts_via_vad_provider_trait() {
        let mut provider: Box<dyn VadProvider> = Box::new(EarshotVadSegmenter::default());
        assert_eq!(provider.id(), "earshot");
        assert_eq!(provider.health().state, ProviderLifecycleState::Operational);

        let source = AudioSource::TestFixture {
            label: "vad-burst-test".to_owned(),
        };
        let t0 = Instant::now();

        // Feed odd-sized incomplete chunks (< 256 samples) simulating fragmented packet loss
        let tiny_chunk = AudioFrame::canonical_16k(source.clone(), t0, vec![0i16; 73]);
        assert!(provider.push_frame(&tiny_chunk).is_empty());

        // Feed a speech segment followed by silence via the trait interface
        let mut speech = synthesize_speech_like_pcm(700);
        speech.resize(speech.len() + VOICE_SAMPLE_RATE_HZ as usize, 0);
        let frame = AudioFrame::canonical_16k(source.clone(), t0, speech);
        let mut emitted = provider.push_frame(&frame);
        if let Some(tail) = provider.flush(&source, t0) {
            emitted.push(tail);
        }
        assert!(!emitted.is_empty());
        assert_eq!(emitted[0].captured_at, t0);
        assert_eq!(emitted[0].source, source);
    }

    #[test]
    fn prolonged_session_bounds_memory_and_maintains_realtime_speed() {
        let mut vad = EarshotVadSegmenter::default();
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
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "Earshot 2.0 VAD exceeded latency budget for 30 s audio: {elapsed:?}"
        );
        assert!(vad.pending_samples.len() < VAD_FRAME_SAMPLES);
    }
}
