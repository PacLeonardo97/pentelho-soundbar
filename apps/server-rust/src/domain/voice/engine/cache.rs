use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use super::contracts::{AudioFormat, SynthesisRequest};

/// Opaque, privacy-preserving cache key for synthesized TTS audio (never stores raw text
/// in plaintext keys, preventing sensitive phrases from leaking in cache listings).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TtsCacheKey {
    pub provider_id: String,
    pub model_id: String,
    pub voice: String,
    pub language: String,
    pub speaker_id: Option<u32>,
    pub speed_milli: u32,
    pub text_sha256: String,
}

impl TtsCacheKey {
    #[must_use]
    pub fn from_request(req: &SynthesisRequest) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(req.text.trim().as_bytes());
        let text_sha256 = hex::encode(hasher.finalize());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let speed_milli = (req.speed.clamp(0.25, 4.0) * 1000.0).round() as u32;
        Self {
            provider_id: req.provider_id.trim().to_ascii_lowercase(),
            model_id: req.model_id.trim().to_owned(),
            voice: req.voice.trim().to_owned(),
            language: req.language.trim().to_ascii_lowercase(),
            speaker_id: req.speaker_id,
            speed_milli,
            text_sha256,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CachedTtsEntry {
    pub wav_path: PathBuf,
    pub format: AudioFormat,
    pub size_bytes: u64,
}

/// Bounded in-memory index for reusable TTS audio (such as pre-generated wake-word prompts
/// and deterministic action confirmations) with explicit entry count and byte-size caps.
#[derive(Debug)]
pub struct BoundedTtsCache {
    max_entries: usize,
    max_total_bytes: u64,
    total_bytes: u64,
    order: VecDeque<TtsCacheKey>,
    entries: HashMap<TtsCacheKey, CachedTtsEntry>,
}

impl Default for BoundedTtsCache {
    fn default() -> Self {
        // Default cap: 64 entries / 32 MiB.
        Self::new(64, 32 * 1024 * 1024)
    }
}

impl BoundedTtsCache {
    #[must_use]
    pub fn new(max_entries: usize, max_total_bytes: u64) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_total_bytes: max_total_bytes.max(1024),
            total_bytes: 0,
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    #[must_use]
    pub fn get(&self, key: &TtsCacheKey) -> Option<&CachedTtsEntry> {
        let entry = self.entries.get(key)?;
        if entry.wav_path.is_file() {
            Some(entry)
        } else {
            None
        }
    }

    pub fn insert(&mut self, key: TtsCacheKey, entry: CachedTtsEntry) {
        if entry.size_bytes > self.max_total_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.size_bytes);
            self.order.retain(|k| k != &key);
        }
        while (self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(entry.size_bytes) > self.max_total_bytes)
            && let Some(oldest) = self.order.pop_front()
        {
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.size_bytes);
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(entry.size_bytes);
        self.order.push_back(key.clone());
        self.entries.insert(key, entry);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_bytes = 0;
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}
