use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::domain::voice::engine::{
    ActivationPolicy, KwsDetection, ProviderCapabilities, ProviderCategory, ProviderHealth,
    ProviderLifecycleState, VoiceError, WakeWordDetector,
};
use crate::domain::voice::ports::SpeechRecognizer;
use crate::domain::voice::trigger_engine::normalize_text;
use crate::domain::voice::vosk::build_wake_word_grammar;
use crate::shared::error::AppResult;

/// Result of running the Wake Word check on an utterance.
#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordDetection {
    pub detected: bool,
    pub confidence: f64,
    pub latency_ms: i64,
}

/// Evaluates whether `raw_text` (including restricted-grammar `[unk]` noise tokens from Vosk)
/// satisfies the wake-word match policy:
/// - `ActivationPolicy::Isolated` (default): utterance must equal `wake_word`, allowing at most
///   one leading/trailing `[unk]` token (e.g. `TeamSpeak` mic click / breath during VAD pre-roll),
///   while rejecting multi-word casual sentences.
/// - `ActivationPolicy::SinglePhrase`: utterance must start with `wake_word` (allowing at most
///   one leading `[unk]` mic-click token), followed by optional command words or `[unk]` tokens
///   representing out-of-grammar command speech, while rejecting wake word embedded in the middle
///   or end of casual sentences.
#[must_use]
pub fn evaluate_wake_word_text(
    raw_text: &str,
    wake_word: &str,
    policy: ActivationPolicy,
) -> (bool, Option<String>) {
    let norm_wake = normalize_text(wake_word);
    if norm_wake.is_empty() {
        return (false, None);
    }

    // Tokenize preserving `[unk]` markers separately from real words before normalization.
    let raw_tokens: Vec<String> = raw_text
        .split_whitespace()
        .filter_map(|tok| {
            if tok.eq_ignore_ascii_case("[unk]") {
                Some("[unk]".to_owned())
            } else {
                let n = normalize_text(tok);
                (!n.is_empty()).then_some(n)
            }
        })
        .collect();
    if raw_tokens.is_empty() {
        return (false, None);
    }

    let wake_tokens: Vec<&str> = norm_wake.split_whitespace().collect();
    let wake_len = wake_tokens.len();

    // Count leading `[unk]` noise tokens (allow at most 1 for TeamSpeak mic click / breath).
    let leading_unk = raw_tokens.iter().take_while(|t| *t == "[unk]").count();
    if leading_unk > 1 || raw_tokens.len() < leading_unk + wake_len {
        return (false, None);
    }

    // Wake word must appear immediately after at most 1 leading `[unk]`.
    let candidate = &raw_tokens[leading_unk..leading_unk + wake_len];
    if !candidate
        .iter()
        .zip(wake_tokens.iter())
        .all(|(a, b)| a == b)
    {
        return (false, None);
    }

    let trailing_tokens = &raw_tokens[leading_unk + wake_len..];
    if trailing_tokens.is_empty() {
        return (true, None);
    }

    match policy {
        ActivationPolicy::Isolated => {
            // Allow at most 1 trailing `[unk]` breath/noise token; reject real words or long utterances.
            if trailing_tokens.len() == 1 && trailing_tokens[0] == "[unk]" {
                (true, None)
            } else {
                (false, None)
            }
        }
        ActivationPolicy::SinglePhrase => {
            let real_trailing: Vec<&str> = trailing_tokens
                .iter()
                .filter(|t| *t != "[unk]")
                .map(String::as_str)
                .collect();
            let trailing = if real_trailing.is_empty() {
                None
            } else {
                Some(real_trailing.join(" "))
            };
            (true, trailing)
        }
    }
}

/// Computes the conservative minimum confidence threshold for wake-word detection.
#[must_use]
pub fn kws_confidence_threshold(sensitivity: f64) -> f64 {
    (1.0 - sensitivity.clamp(0.0, 1.0) * 0.5).clamp(0.50, 0.95)
}

/// Adapter implementing the pure-domain [`WakeWordDetector`] contract backed by Vosk
/// restricted-grammar recognition (transitional KWS provider with real confidence validation).
pub struct VoskWakeWordDetector {
    recognizer: Arc<dyn SpeechRecognizer>,
}

impl VoskWakeWordDetector {
    #[must_use]
    pub fn new(recognizer: Arc<dyn SpeechRecognizer>) -> Self {
        Self { recognizer }
    }
}

impl WakeWordDetector for VoskWakeWordDetector {
    fn activate_model(&self, model_id: &str) -> Result<(), VoiceError> {
        self.recognizer
            .preload_model(model_id)
            .map_err(|err| err.into_voice_error("vosk_kws", "kws", Some(model_id), None))
    }

    fn id(&self) -> &'static str {
        "vosk_kws"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: true,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned()],
            sample_rates_hz: vec![16_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        let probe = self.recognizer.probe();
        ProviderHealth {
            provider_id: "vosk_kws".to_owned(),
            display_name: "Vosk Restricted-Grammar KWS (Transitional)".to_owned(),
            category: ProviderCategory::Kws,
            state: if probe.available {
                self.recognizer.lifecycle_state()
            } else {
                ProviderLifecycleState::Unavailable
            },
            capabilities: self.capabilities(),
            latency_ms: probe.latency_ms,
            detail: Some(
                "Restricted grammar [wake_word, [unk]] with unknown-score rejection".to_owned(),
            ),
            last_error: probe.error,
        }
    }

    fn detect(
        &self,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        policy: ActivationPolicy,
    ) -> Result<KwsDetection, VoiceError> {
        let norm_wake = normalize_text(wake_word);
        if norm_wake.is_empty() {
            return Ok(KwsDetection {
                detected: false,
                provider_id: self.id().to_owned(),
                wake_word: String::new(),
                score: None,
                latency_ms: 0,
                trailing_command_text: None,
            });
        }
        let grammar = build_wake_word_grammar(&norm_wake);
        let hyp = self
            .recognizer
            .recognize_restricted(pcm_16k_mono, &grammar)
            .map_err(|err| {
                VoiceError::recoverable("vosk_kws", err.to_string()).context("kws", None, None)
            })?;

        // Unknown / missing score (`<= 0.0`) is represented as `None` and NEVER accepted.
        let score = if hyp.confidence > 0.0 && hyp.confidence.is_finite() {
            Some(hyp.confidence.clamp(0.0, 1.0))
        } else {
            None
        };
        let threshold = kws_confidence_threshold(sensitivity);
        let (matched, trailing) = evaluate_wake_word_text(&hyp.text, &norm_wake, policy);
        let detected = matched && score.is_some_and(|s| s >= threshold);

        Ok(KwsDetection {
            detected,
            provider_id: self.id().to_owned(),
            wake_word: norm_wake,
            score,
            latency_ms: hyp.latency_ms,
            trailing_command_text: if detected { trailing } else { None },
        })
    }

    fn reset(&self) {}
}

/// Detects the configured wake word using Vosk restricted grammar (`[wake_word, "[unk]"]`)
/// and tracks per-speaker active command windows (`wake_word_timeout_seconds`).
#[derive(Debug, Default)]
pub struct WakeWordState {
    active_until: HashMap<u16, Instant>,
}

impl WakeWordState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs restricted-grammar recognition to detect the wake word in a PCM utterance
    /// (prefix-only single-phrase policy: rejects wake word in the middle/end of casual speech
    /// and rejects missing/unknown confidence scores).
    pub fn detect_in_pcm(
        &mut self,
        recognizer: &dyn SpeechRecognizer,
        speaker_id: u16,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        timeout_seconds: u32,
    ) -> AppResult<WakeWordDetection> {
        self.detect_in_pcm_with_policy(
            recognizer,
            speaker_id,
            pcm_16k_mono,
            wake_word,
            sensitivity,
            timeout_seconds,
            ActivationPolicy::SinglePhrase,
        )
    }

    /// Runs restricted-grammar recognition with an explicit [`ActivationPolicy`].
    #[allow(clippy::too_many_arguments)]
    pub fn detect_in_pcm_with_policy(
        &mut self,
        recognizer: &dyn SpeechRecognizer,
        speaker_id: u16,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        timeout_seconds: u32,
        policy: ActivationPolicy,
    ) -> AppResult<WakeWordDetection> {
        let norm_wake = normalize_text(wake_word);
        if norm_wake.is_empty() {
            return Ok(WakeWordDetection {
                detected: false,
                confidence: 0.0,
                latency_ms: 0,
            });
        }
        let grammar = build_wake_word_grammar(&norm_wake);
        let hyp = recognizer.recognize_restricted(pcm_16k_mono, &grammar)?;
        let threshold = kws_confidence_threshold(sensitivity);
        let (matched, _) = evaluate_wake_word_text(&hyp.text, &norm_wake, policy);
        let has_valid_score = hyp.confidence.is_finite() && hyp.confidence > 0.0;
        let detected = matched && has_valid_score && hyp.confidence >= threshold;

        if detected {
            self.activate(
                speaker_id,
                Duration::from_secs(u64::from(timeout_seconds.max(1))),
            );
        }

        Ok(WakeWordDetection {
            detected,
            confidence: if has_valid_score {
                hyp.confidence.clamp(0.0, 1.0)
            } else {
                0.0
            },
            latency_ms: hyp.latency_ms,
        })
    }

    pub fn activate(&mut self, speaker_id: u16, window: Duration) {
        self.active_until
            .insert(speaker_id, Instant::now() + window);
    }

    #[must_use]
    pub fn is_active(&self, speaker_id: u16) -> bool {
        self.active_until
            .get(&speaker_id)
            .is_some_and(|deadline| Instant::now() <= *deadline)
    }

    pub fn consume(&mut self, speaker_id: u16) {
        self.active_until.remove(&speaker_id);
    }

    pub fn clear(&mut self) {
        self.active_until.clear();
    }
}

/// Checks whether a transcribed utterance is the wake word or starts with the wake word
/// prefix and returns `(wake_word_present, command_text_without_wake_word)`.
///
/// Never matches the wake word embedded in the middle or at the end of a casual sentence.
#[must_use]
pub fn strip_wake_word_prefix(raw_text: &str, wake_word: &str) -> (bool, String) {
    let norm_wake = normalize_text(wake_word);
    if norm_wake.is_empty() {
        return (false, raw_text.trim().to_owned());
    }

    let trimmed = raw_text.trim();
    let norm_full = normalize_text(trimmed);
    if norm_full == norm_wake {
        return (true, String::new());
    }
    if let Some(rest) = norm_full.strip_prefix(&format!("{norm_wake} ")) {
        return (true, rest.trim().to_owned());
    }
    (false, norm_full)
}
