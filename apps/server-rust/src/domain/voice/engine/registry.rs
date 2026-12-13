use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use super::contracts::{
    ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState, SttProvider,
    TtsProvider, VadProvider, WakeWordDetector,
};

struct RegisteredEntry {
    health: ProviderHealth,
}
type VadFactory = Arc<dyn Fn() -> Box<dyn VadProvider> + Send + Sync>;

/// Central registry for Voice Engine providers across VAD, KWS, STT, and TTS.
///
/// Tracks lifecycle state independently from registration so a compiled/registered provider
/// is never reported as `Operational` until explicitly validated/initialized.
#[derive(Clone, Default)]
pub struct VoiceProviderRegistry {
    entries: Arc<RwLock<BTreeMap<(ProviderCategory, String), RegisteredEntry>>>,
    kws: Arc<RwLock<BTreeMap<String, Arc<dyn WakeWordDetector>>>>,
    kws_aliases: Arc<RwLock<BTreeMap<String, String>>>,
    stt: Arc<RwLock<BTreeMap<String, Arc<dyn SttProvider>>>>,
    tts: Arc<RwLock<BTreeMap<String, Arc<dyn TtsProvider>>>>,
    vad: Arc<RwLock<BTreeMap<String, VadFactory>>>,
    tts_fallback_order: Arc<RwLock<Vec<String>>>,
}

impl VoiceProviderRegistry {
    pub fn register_kws_alias(&self, alias: &str, provider: &str) {
        self.kws_aliases
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(alias.to_owned(), provider.to_owned());
    }
    pub fn set_tts_fallback_order(&self, order: Vec<String>) {
        *self
            .tts_fallback_order
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = order;
    }
    #[must_use]
    pub fn tts_fallbacks(&self, primary: &str) -> Vec<Arc<dyn TtsProvider>> {
        self.tts_fallback_order
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|id| id.as_str() != primary)
            .filter_map(|id| self.get_tts(id))
            .filter(|provider| provider.capabilities().offline)
            .collect()
    }
    pub fn register_vad(&self, factory: impl Fn() -> Box<dyn VadProvider> + Send + Sync + 'static) {
        let health = factory().health();
        let id = health.provider_id.clone();
        self.entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                (ProviderCategory::Vad, id.clone()),
                RegisteredEntry { health },
            );
        self.vad
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, Arc::new(factory));
    }
    #[must_use]
    pub fn create_vad(&self, id: &str) -> Option<Box<dyn VadProvider>> {
        self.vad
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .map(|factory| factory())
    }
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_metadata(
        &self,
        category: ProviderCategory,
        provider_id: impl Into<String>,
        display_name: impl Into<String>,
        capabilities: ProviderCapabilities,
    ) {
        let id = provider_id.into();
        let health = ProviderHealth {
            provider_id: id.clone(),
            display_name: display_name.into(),
            category,
            state: ProviderLifecycleState::Registered,
            capabilities,
            latency_ms: None,
            detail: None,
            last_error: None,
        };
        let mut guard = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert((category, id), RegisteredEntry { health });
    }

    pub fn register_kws(&self, detector: Arc<dyn WakeWordDetector>) {
        let health = detector.health();
        let id = detector.id().to_owned();
        {
            let mut entries = self
                .entries
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            entries.insert(
                (ProviderCategory::Kws, id.clone()),
                RegisteredEntry { health },
            );
        }
        let mut map = self
            .kws
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.insert(id, detector);
    }

    pub fn register_stt(&self, provider: Arc<dyn SttProvider>) {
        let health = provider.health();
        let id = provider.id().to_owned();
        {
            let mut entries = self
                .entries
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            entries.insert(
                (ProviderCategory::Stt, id.clone()),
                RegisteredEntry { health },
            );
        }
        let mut map = self
            .stt
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.insert(id, provider);
    }

    pub fn register_tts(&self, provider: Arc<dyn TtsProvider>) {
        let health = provider.health();
        let id = provider.id().to_owned();
        {
            let mut entries = self
                .entries
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            entries.insert(
                (ProviderCategory::Tts, id.clone()),
                RegisteredEntry { health },
            );
        }
        let mut map = self
            .tts
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.insert(id, provider);
    }

    pub fn set_state(
        &self,
        category: ProviderCategory,
        provider_id: &str,
        state: ProviderLifecycleState,
        detail: Option<String>,
        last_error: Option<String>,
    ) -> bool {
        let mut guard = self
            .entries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = guard.get_mut(&(category, provider_id.to_owned())) {
            entry.health.state = state;
            entry.health.detail = detail;
            entry.health.last_error = last_error;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn get_kws(&self, provider_id: &str) -> Option<Arc<dyn WakeWordDetector>> {
        let aliases = self
            .kws_aliases
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let provider_id = aliases.get(provider_id).map_or(provider_id, String::as_str);
        let guard = self
            .kws
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(provider_id).cloned()
    }

    #[must_use]
    pub fn get_stt(&self, provider_id: &str) -> Option<Arc<dyn SttProvider>> {
        let guard = self
            .stt
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(provider_id).cloned()
    }

    #[must_use]
    pub fn all_stt(&self) -> Vec<Arc<dyn SttProvider>> {
        let guard = self
            .stt
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.values().cloned().collect()
    }

    #[must_use]
    pub fn all_tts(&self) -> Vec<Arc<dyn TtsProvider>> {
        self.tts
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn all_kws(&self) -> Vec<Arc<dyn WakeWordDetector>> {
        let guard = self
            .kws
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.values().cloned().collect()
    }

    #[must_use]
    pub fn get_tts(&self, provider_id: &str) -> Option<Arc<dyn TtsProvider>> {
        let guard = self
            .tts
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(provider_id).cloned()
    }

    #[must_use]
    pub fn health_snapshot(&self) -> Vec<ProviderHealth> {
        let guard = self
            .entries
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.values().map(|e| e.health.clone()).collect()
    }

    #[must_use]
    pub fn health_for(
        &self,
        category: ProviderCategory,
        provider_id: &str,
    ) -> Option<ProviderHealth> {
        let guard = self
            .entries
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(&(category, provider_id.to_owned()))
            .map(|e| e.health.clone())
    }
}
