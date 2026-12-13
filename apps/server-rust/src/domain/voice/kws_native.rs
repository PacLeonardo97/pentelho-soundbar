//! Pure-Rust native Keyword Spotting (KWS) detector using MFCC + Sakoe-Chiba DTW.
//!
//! Zero Python, zero external FFI, zero `candle-core` breakage, ARM64/RPi5 & macOS native.
//! Enrolls 16 kHz (or any WAV converted via `audio_convert`) reference samples of the wake word
//! (e.g. `"Pentelho"`) stored under `data/models/kws/*.wav` and computes calibrated acoustic
//! similarity scores in `[0.0, 1.0]` with bounded frame and DTW windows.

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use crate::domain::voice::engine::audio_convert::parse_wav_to_canonical_16k_mono;
use crate::domain::voice::engine::{
    ActivationPolicy, KwsDetection, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, VoiceError, WakeWordDetector,
};
use crate::domain::voice::trigger_engine::normalize_text;

/// New enrollments encode phrases as `ola_pentelho__<uuid>.wav`.
/// Preserve the legacy `pentelho_1.wav` prefix convention.
pub fn keyword_from_template_id(id: &str) -> String {
    let stem = id.strip_suffix(".wav").unwrap_or(id);
    let keyword = if let Some((word, _)) = stem.split_once("__") {
        word.replace('_', " ")
    } else {
        stem.split(['_', '-', '.'])
            .next()
            .unwrap_or(stem)
            .to_owned()
    };
    normalize_text(&keyword)
}

const FFT_LEN: usize = 512;
const FRAME_LEN: usize = 400; // 25 ms @ 16 kHz
const HOP_LEN: usize = 160; // 10 ms @ 16 kHz
const NUM_MEL_BANDS: usize = 20;
const NUM_MFCC: usize = 12; // C1..C12 (C0 dropped for volume invariance)
const SILENCE_RMS_THRESHOLD: f64 = 220.0;
const MAX_FRAMES: usize = 200; // cap ~2.0 s of active wake-word speech

#[derive(Debug, Clone)]
pub struct EnrolledKeywordTemplate {
    pub name: String,
    pub keyword_norm: String,
    pub mfcc_frames: Vec<[f64; NUM_MFCC]>,
}

/// Pure-Rust MFCC + DTW wake-word detector supporting custom `"Pentelho"` reference `.wav` models.
#[derive(Clone)]
pub struct NativeAcousticKwsDetector {
    kws_dir: PathBuf,
    templates: Arc<RwLock<Vec<EnrolledKeywordTemplate>>>,
    reload_lock: Arc<Mutex<()>>,
}

impl NativeAcousticKwsDetector {
    #[must_use]
    pub fn from_env(data_root: &Path) -> Self {
        let dir = data_root.join("models").join("kws");
        let detector = Self {
            kws_dir: dir,
            templates: Arc::new(RwLock::new(Vec::new())),
            reload_lock: Arc::default(),
        };
        detector.reload_templates();
        detector
    }

    #[must_use]
    pub fn with_templates(templates: Vec<EnrolledKeywordTemplate>) -> Self {
        Self {
            kws_dir: PathBuf::new(),
            templates: Arc::new(RwLock::new(templates)),
            reload_lock: Arc::default(),
        }
    }

    /// Scans `data/models/kws/*.wav` and loads/extracts MFCC templates into memory.
    pub fn reload_templates(&self) -> usize {
        let _reload = self
            .reload_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.kws_dir.as_os_str().is_empty() {
            return self
                .templates
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len();
        }
        if !self.kws_dir.is_dir() {
            self.templates
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            return 0;
        }
        let mut loaded = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.kws_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(path) = crate::shared::security::assert_scoped_path(&self.kws_dir, &path)
                else {
                    continue;
                };
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_ascii_lowercase);
                if ext.as_deref() != Some("wav") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if loaded.len() >= 64 {
                    break;
                }
                if !std::fs::metadata(&path)
                    .is_ok_and(|metadata| metadata.len() <= 10 * 1024 * 1024)
                {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let Ok((pcm, _fmt)) = parse_wav_to_canonical_16k_mono(&bytes) else {
                    continue;
                };
                let mfcc_frames = extract_mfcc_frames(&pcm);
                if mfcc_frames.len() < 8 {
                    continue;
                }
                // Derive normalized keyword prefix from filename (e.g. "pentelho_1.wav" -> "pentelho").
                let keyword = keyword_from_template_id(stem);
                loaded.push(EnrolledKeywordTemplate {
                    name: stem.to_owned(),
                    keyword_norm: keyword,
                    mfcc_frames,
                });
            }
        }
        let count = loaded.len();
        let mut guard = self
            .templates
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = loaded;
        count
    }

    /// Enrolls a single 16 kHz mono PCM sample in memory for `keyword` (used by tests & live enrollment).
    pub fn enroll_pcm(&self, name: impl Into<String>, keyword: &str, pcm_16k_mono: &[i16]) -> bool {
        let mfcc_frames = extract_mfcc_frames(pcm_16k_mono);
        if mfcc_frames.len() < 8 {
            return false;
        }
        let mut guard = self
            .templates
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.push(EnrolledKeywordTemplate {
            name: name.into(),
            keyword_norm: normalize_text(keyword),
            mfcc_frames,
        });
        true
    }

    #[must_use]
    pub fn template_count(&self) -> usize {
        self.templates
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

impl WakeWordDetector for NativeAcousticKwsDetector {
    fn model_wake_word(&self, model_id: &str) -> Option<String> {
        Some(keyword_from_template_id(model_id))
    }

    fn activate_model(&self, model_id: &str) -> Result<(), VoiceError> {
        self.reload_templates();
        let name = model_id.strip_suffix(".wav").unwrap_or(model_id);
        if !self
            .templates
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|template| template.name == name)
        {
            return Err(VoiceError::recoverable(
                "native_kws",
                "Template acústico ausente ou inválido",
            )
            .context("kws", Some(model_id), None));
        }
        Ok(())
    }
    fn id(&self) -> &'static str {
        "native_kws"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            streaming: false,
            offline: true,
            supports_custom_models: true,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned(), "multilingual".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        let count = self.template_count();
        let (state, detail, last_error) = if count > 0 {
            (
                ProviderLifecycleState::Operational,
                Some(format!(
                    "Pure-Rust MFCC+DTW KWS ({count} amostras de referência carregadas)"
                )),
                None,
            )
        } else {
            (
                ProviderLifecycleState::Unavailable,
                Some("Pure-Rust MFCC+DTW KWS (aguardando amostras .wav)".to_owned()),
                Some(
                    "Nenhuma amostra .wav da wake word encontrada em data/models/kws/. Importe amostras 'pentelho_*.wav' para ativar."
                        .to_owned(),
                ),
            )
        };
        ProviderHealth {
            provider_id: "native_kws".to_owned(),
            display_name: "Native Acoustic KWS (Pure-Rust MFCC+DTW)".to_owned(),
            category: ProviderCategory::Kws,
            state,
            capabilities: self.capabilities(),
            latency_ms: None,
            detail,
            last_error,
        }
    }

    fn detect(
        &self,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        policy: ActivationPolicy,
    ) -> Result<KwsDetection, VoiceError> {
        let started = Instant::now();
        let wake_norm = normalize_text(wake_word);
        if wake_norm.is_empty() {
            return Ok(KwsDetection {
                detected: false,
                provider_id: "native_kws".to_owned(),
                wake_word: wake_word.to_owned(),
                score: Some(0.0),
                latency_ms: 0,
                trailing_command_text: None,
            });
        }

        let query_frames = extract_mfcc_frames(pcm_16k_mono);
        if query_frames.len() < 4 {
            return Ok(KwsDetection {
                detected: false,
                provider_id: "native_kws".to_owned(),
                wake_word: wake_word.to_owned(),
                score: Some(0.0),
                latency_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                trailing_command_text: None,
            });
        }

        let templates = self
            .templates
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The listening session supplies the active word. Every enrolled sample of
        // that word participates, including in non-mutating laboratory tests.
        let matching: Vec<&EnrolledKeywordTemplate> = templates
            .iter()
            .filter(|t| t.keyword_norm == wake_norm)
            .collect();
        if matching.is_empty() {
            return Err(VoiceError::recoverable(
                "native_kws",
                "Modelo KWS de referência não encontrado para native_kws",
            )
            .context("kws", None, None));
        }

        let query_frames = extract_mfcc_frames(pcm_16k_mono);
        if query_frames.len() < 8 {
            return Ok(KwsDetection {
                detected: false,
                provider_id: "native_kws".to_owned(),
                wake_word: wake_word.to_owned(),
                score: Some(0.0),
                latency_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                trailing_command_text: None,
            });
        }

        let mut best_score = 0.0f64;
        for tpl in matching {
            let sim = match policy {
                ActivationPolicy::Isolated => {
                    dtw_cosine_similarity(&query_frames, &tpl.mfcc_frames)
                }
                ActivationPolicy::SinglePhrase => {
                    // For single-phrase utterances ("Pentelho, toca música..."), scan leading
                    // prefix windows sized around the wake-word template duration.
                    let tpl_len = tpl.mfcc_frames.len();
                    let mut best_prefix = 0.0f64;
                    let min_len = ((tpl_len * 7) / 10).clamp(8, query_frames.len());
                    let max_len = ((tpl_len * 16) / 10).clamp(8, query_frames.len());
                    for win_len in (min_len..=max_len).step_by(2) {
                        // Normalize each candidate independently: command phonemes must not
                        // alter the wake word's CMVN statistics.
                        let mut prefix = query_frames[..win_len].to_vec();
                        normalize_mfcc(&mut prefix);
                        let prefix_sim = dtw_cosine_similarity(&prefix, &tpl.mfcc_frames);
                        if prefix_sim > best_prefix {
                            best_prefix = prefix_sim;
                        }
                    }
                    best_prefix
                }
            };
            if sim > best_score {
                best_score = sim;
            }
        }
        let threshold = sensitivity.clamp(0.45, 0.98);
        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);

        Ok(KwsDetection {
            detected: best_score >= threshold,
            provider_id: "native_kws".to_owned(),
            wake_word: wake_word.to_owned(),
            score: Some(best_score),
            latency_ms,
            trailing_command_text: None,
        })
    }

    fn reset(&self) {}

    fn reload_templates(&self) -> usize {
        Self::reload_templates(self)
    }
}

/// Extracts CMVN-normalized 12-band MFCC feature vectors from 16 kHz mono PCM, trimming
/// leading/trailing silence so DTW compares only active voiced speech.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn extract_mfcc_frames(pcm: &[i16]) -> Vec<[f64; NUM_MFCC]> {
    if pcm.len() < FRAME_LEN {
        return Vec::new();
    }

    // 1. Pre-emphasis filter: y[n] = x[n] - 0.97 * x[n-1]
    let mut pre = Vec::with_capacity(pcm.len());
    pre.push(f64::from(pcm[0]));
    for i in 1..pcm.len() {
        pre.push(f64::from(pcm[i]) - 0.97 * f64::from(pcm[i - 1]));
    }

    // 2. Frame slicing + energy trimming
    let mut active_starts = Vec::new();
    let mut pos = 0usize;
    while pos + FRAME_LEN <= pcm.len() {
        let energy: f64 = pcm[pos..pos + FRAME_LEN]
            .iter()
            .map(|&s| {
                let v = f64::from(s);
                v * v
            })
            .sum::<f64>()
            / FRAME_LEN as f64;
        if energy.sqrt() >= SILENCE_RMS_THRESHOLD {
            active_starts.push(pos);
        }
        pos += HOP_LEN;
    }
    let (Some(&first_pos), Some(&last_pos)) = (active_starts.first(), active_starts.last()) else {
        return Vec::new();
    };

    // Integrate triangular Mel bands over FFT power, rather than sampling single
    // frequencies (which makes features unstable under small pitch/prosody changes).
    let hamming: Vec<f64> = (0..FRAME_LEN)
        .map(|n| 0.54 - 0.46 * (2.0 * PI * n as f64 / (FRAME_LEN - 1) as f64).cos())
        .collect();
    let roots: Vec<_> = (0..FFT_LEN / 2)
        .map(|i| {
            let angle = -2.0 * PI * i as f64 / FFT_LEN as f64;
            (angle.cos(), angle.sin())
        })
        .collect();
    let edges = mel_band_center_freqs_hz(NUM_MEL_BANDS + 2, 0.0, 8000.0);
    let mut filters = vec![[0.0f64; FFT_LEN / 2 + 1]; NUM_MEL_BANDS];
    for (band, filter) in filters.iter_mut().enumerate() {
        let (left, center, right) = (edges[band], edges[band + 1], edges[band + 2]);
        for (bin, weight) in filter.iter_mut().enumerate() {
            let frequency = bin as f64 * 16_000.0 / FFT_LEN as f64;
            *weight = ((frequency - left) / (center - left))
                .min((right - frequency) / (right - center))
                .clamp(0.0, 1.0);
        }
    }

    let mut frames = Vec::new();
    let mut cursor = first_pos;
    while cursor <= last_pos && cursor + FRAME_LEN <= pre.len() && frames.len() < MAX_FRAMES {
        let mut real = [0.0f64; FFT_LEN];
        let mut imaginary = [0.0f64; FFT_LEN];
        for n in 0..FRAME_LEN {
            real[n] = pre[cursor + n] * hamming[n];
        }
        fft_power_spectrum(&mut real, &mut imaginary, &roots);
        let mut log_energies = [0.0f64; NUM_MEL_BANDS];
        for (band, filter) in filters.iter().enumerate() {
            let energy = filter
                .iter()
                .enumerate()
                .map(|(bin, weight)| {
                    weight * (real[bin] * real[bin] + imaginary[bin] * imaginary[bin])
                })
                .sum::<f64>()
                / FFT_LEN as f64;
            log_energies[band] = energy.max(1e-10).ln();
        }

        // DCT-II for coefficients C1..C12 (skipping C0 DC energy for volume invariance)
        let mut mfcc = [0.0f64; NUM_MFCC];
        for (k_idx, coeff) in mfcc.iter_mut().enumerate() {
            let k = (k_idx + 1) as f64;
            let mut sum = 0.0f64;
            for (m, &e) in log_energies.iter().enumerate() {
                sum += e * (PI * k * (m as f64 + 0.5) / NUM_MEL_BANDS as f64).cos();
            }
            *coeff = sum;
        }
        frames.push(mfcc);
        cursor += HOP_LEN;
    }

    normalize_mfcc(&mut frames);
    frames
}

#[allow(clippy::cast_precision_loss)]
fn mel_band_center_freqs_hz(bands: usize, min_hz: f64, max_hz: f64) -> Vec<f64> {
    let hz_to_mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
    let mel_to_hz = |mel: f64| 700.0 * (10.0f64.powf(mel / 2595.0) - 1.0);
    let low_mel = hz_to_mel(min_hz);
    let high_mel = hz_to_mel(max_hz);
    let step = (high_mel - low_mel) / (bands as f64 + 1.0);
    (1..=bands)
        .map(|i| mel_to_hz(low_mel + step * i as f64))
        .collect()
}

/// Computes Sakoe-Chiba banded DTW cosine similarity in `[0.0, 1.0]` between two MFCC sequences.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn dtw_cosine_similarity(a: &[[f64; NUM_MFCC]], b: &[[f64; NUM_MFCC]]) -> f64 {
    let n = a.len();
    let m = b.len();
    if n == 0 || m == 0 {
        return 0.0;
    }
    // Reject extreme utterance-length ratios (e.g. long casual sentence vs short "Pentelho").
    if n > m * 3 || m > n * 3 {
        return 0.0;
    }

    let band = n.abs_diff(m).max(12) + 8;
    let mut prev = vec![f64::INFINITY; m + 1];
    let mut curr = vec![f64::INFINITY; m + 1];
    prev[0] = 0.0;

    for i in 1..=n {
        curr.fill(f64::INFINITY);
        let j_start = i.saturating_sub(band).max(1);
        let j_end = (i + band).min(m);
        for j in j_start..=j_end {
            let cost = cosine_distance(&a[i - 1], &b[j - 1]);
            let best_prev = prev[j].min(curr[j - 1]).min(prev[j - 1]);
            curr[j] = cost + best_prev;
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    let total_cost = prev[m];
    if !total_cost.is_finite() {
        return 0.0;
    }
    // Average per-step cosine distance lies in [0.0, 2.0]; map cleanly to similarity [0.0, 1.0].
    let avg_dist = total_cost / (n.max(m) as f64);
    (1.0 - (avg_dist / 1.5)).clamp(0.0, 1.0)
}

fn cosine_distance(a: &[f64; NUM_MFCC], b: &[f64; NUM_MFCC]) -> f64 {
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for i in 0..NUM_MFCC {
        dot += a[i] * b[i];
        norm_a += a[i] * a[i];
        norm_b += b[i] * b[i];
    }
    let denom = (norm_a * norm_b).sqrt();
    if denom < 1e-9 {
        return 1.0;
    }
    (1.0 - (dot / denom).clamp(-1.0, 1.0)).clamp(0.0, 2.0)
}

#[allow(clippy::cast_precision_loss)]
fn normalize_mfcc(frames: &mut [[f64; NUM_MFCC]]) {
    if frames.len() >= 2 {
        let n = frames.len() as f64;
        for d in 0..NUM_MFCC {
            let mean = frames.iter().map(|f| f[d]).sum::<f64>() / n;
            let var = frames
                .iter()
                .map(|f| {
                    let diff = f[d] - mean;
                    diff * diff
                })
                .sum::<f64>()
                / n;
            let std_dev = var.sqrt().max(1e-6);
            for f in frames.iter_mut() {
                f[d] = (f[d] - mean) / std_dev;
            }
        }
    }
}

fn fft_power_spectrum(real: &mut [f64; 512], imaginary: &mut [f64; 512], roots: &[(f64, f64)]) {
    for index in 0usize..512 {
        let reversed = index.reverse_bits() >> (usize::BITS - 9);
        if reversed > index {
            real.swap(index, reversed);
            imaginary.swap(index, reversed);
        }
    }
    let mut width = 2;
    while width <= 512 {
        for start in (0..512).step_by(width) {
            for offset in 0..width / 2 {
                let (cosine, sine) = roots[offset * 512 / width];
                let left = start + offset;
                let right = left + width / 2;
                let re = cosine * real[right] - sine * imaginary[right];
                let im = sine * real[right] + cosine * imaginary[right];
                real[right] = real[left] - re;
                imaginary[right] = imaginary[left] - im;
                real[left] += re;
                imaginary[left] += im;
            }
        }
        width *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_integrates_impulse_energy_without_spectral_loss() {
        let mut real = [0.0; 512];
        let mut imaginary = [0.0; 512];
        real[0] = 1.0;
        let roots: Vec<_> = (0u32..256)
            .map(|index| {
                let angle = -2.0 * PI * f64::from(index) / 512.0;
                (angle.cos(), angle.sin())
            })
            .collect();
        fft_power_spectrum(&mut real, &mut imaginary, &roots);
        assert!(real.iter().all(|value| (*value - 1.0).abs() < 1e-10));
        assert!(imaginary.iter().all(|value| value.abs() < 1e-10));
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    fn synth_syllable_sweep(samples: usize, f0: f64, f1: f64, amp: f64) -> Vec<i16> {
        let mut out = Vec::with_capacity(samples);
        let mut phase = 0.0f64;
        for i in 0..samples {
            let t = i as f64 / samples.max(1) as f64;
            let freq = f0 + (f1 - f0) * t;
            // Three-syllable amplitude envelope mimicking "Pen-te-lho"
            let env = (t * 3.0 * PI).sin().abs().powf(0.6);
            phase += 2.0 * PI * freq / 16_000.0;
            let s = (phase.sin() + 0.45 * (2.2 * phase).sin()) * env * amp;
            out.push(s.clamp(-30_000.0, 30_000.0) as i16);
        }
        out
    }

    fn write_wav_16k_mono(path: &Path, samples: &[i16]) {
        let data_len = u32::try_from(samples.len() * 2).expect("len");
        let mut buf = Vec::with_capacity(44 + samples.len() * 2);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_len).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&16_000u32.to_le_bytes());
        buf.extend_from_slice(&32_000u32.to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        for &s in samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, buf).expect("write wav");
    }

    #[test]
    fn native_kws_detects_pentelho_isolated_and_single_phrase_while_rejecting_noise_and_tones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let kws_dir = dir.path().join("models").join("kws");
        std::fs::create_dir_all(&kws_dir).expect("mkdir kws");
        let pentelho = synth_syllable_sweep(9_600, 220.0, 680.0, 14_000.0);
        write_wav_16k_mono(&kws_dir.join("pentelho_01.wav"), &pentelho);

        let detector = NativeAcousticKwsDetector::from_env(dir.path());
        assert_eq!(detector.reload_templates(), 1);

        let pentelho_var = synth_syllable_sweep(10_400, 225.0, 670.0, 11_000.0);
        let isolated = detector
            .detect(&pentelho_var, "Pentelho", 0.70, ActivationPolicy::Isolated)
            .expect("isolated detect");
        assert!(
            isolated.detected,
            "expected positive match, score={:?}",
            isolated.score
        );

        let mut single_phrase = pentelho_var;
        single_phrase.extend(vec![0i16; 1_600]);
        single_phrase.extend(synth_syllable_sweep(32_000, 900.0, 1_900.0, 9_000.0));
        let sp_res = detector
            .detect(
                &single_phrase,
                "Pentelho",
                0.70,
                ActivationPolicy::SinglePhrase,
            )
            .expect("single phrase detect");
        assert!(
            sp_res.detected,
            "expected single-phrase prefix match, score={:?}",
            sp_res.score
        );

        let silence = vec![0i16; 16_000];
        let sil_res = detector
            .detect(&silence, "Pentelho", 0.70, ActivationPolicy::Isolated)
            .expect("silence");
        assert!(!sil_res.detected);

        let unrelated = synth_syllable_sweep(9_600, 2_400.0, 4_200.0, 14_000.0);
        let unrel_res = detector
            .detect(&unrelated, "Pentelho", 0.85, ActivationPolicy::Isolated)
            .expect("unrelated");
        assert!(
            !unrel_res.detected,
            "unexpected false positive on unrelated pattern, score={:?}",
            unrel_res.score
        );
    }
}
