use std::collections::HashMap;
use std::time::{Duration, Instant};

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

    /// Runs restricted-grammar recognition to detect the wake word in a PCM utterance.
    pub fn detect_in_pcm(
        &mut self,
        recognizer: &dyn SpeechRecognizer,
        speaker_id: u16,
        pcm_16k_mono: &[i16],
        wake_word: &str,
        sensitivity: f64,
        timeout_seconds: u32,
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
        let norm_text = normalize_text(&hyp.text);
        // Require a conservative floor (>= 0.50, default 0.65 at sensitivity 0.70) and exact
        // word match so casual words like "papinho" never false-trigger "pentelho".
        let threshold = (1.0 - sensitivity.clamp(0.0, 1.0) * 0.5).clamp(0.50, 0.95);
        let matched =
            norm_text == norm_wake || norm_text.split_whitespace().any(|word| word == norm_wake);
        let detected = matched && hyp.confidence >= threshold;

        if detected {
            self.activate(
                speaker_id,
                Duration::from_secs(u64::from(timeout_seconds.max(1))),
            );
        }

        Ok(WakeWordDetection {
            detected,
            confidence: hyp.confidence,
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

/// Checks whether a transcribed utterance starts with (or contains) the wake word
/// and returns `(wake_word_present, command_text_without_wake_word)`.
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
    let needle = format!(" {norm_wake} ");
    if let Some(idx) = norm_full.find(&needle) {
        let rest = &norm_full[idx + needle.len()..];
        return (true, rest.trim().to_owned());
    }
    if norm_full.ends_with(&format!(" {norm_wake}")) {
        return (true, String::new());
    }
    (false, norm_full)
}
