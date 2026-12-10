//! Opt-in commercial and custom remote `TtsProvider` adapters (Stage 8).
//!
//! All commercial/remote TTS providers are **disabled by default**, never required for core
//! offline operation, redact credentials in `Debug` output, and enforce HTTPS + SSRF protection.

use std::fmt;
use std::net::IpAddr;

use crate::domain::voice::engine::{
    ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState,
    SynthesisRequest, SynthesisResult, TtsProvider, VoiceError,
};

/// Configuration for an opt-in commercial or custom remote TTS provider.
#[derive(Clone)]
pub struct CommercialTtsConfig {
    pub enabled: bool,
    pub endpoint_url: String,
    pub api_key: Option<String>,
    pub region: Option<String>,
    pub voice_id: Option<String>,
    pub timeout_ms: u64,
}

impl Default for CommercialTtsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint_url: String::new(),
            api_key: None,
            region: None,
            voice_id: None,
            timeout_ms: 8_000,
        }
    }
}

impl fmt::Debug for CommercialTtsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommercialTtsConfig")
            .field("enabled", &self.enabled)
            .field("endpoint_url", &self.endpoint_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("region", &self.region)
            .field("voice_id", &self.voice_id)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

/// Validates a remote TTS endpoint against SSRF (requires `https://` and blocks loopback,
/// link-local, metadata, and RFC1918 private networks) without depending on an HTTP client crate.
pub fn validate_remote_tts_endpoint(raw_url: &str) -> Result<String, String> {
    let trimmed = raw_url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err("URL remota TTS deve usar HTTPS".to_owned());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("URL remota TTS sem host válido".to_owned());
    }
    let host_raw = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host_raw.to_ascii_lowercase();
    if host.is_empty() {
        return Err("URL remota TTS sem host".to_owned());
    }
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(format!("Host local/interno bloqueado por SSRF: {host}"));
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && is_non_public_ip(ip)
    {
        return Err(format!(
            "Endereço IP privado/local bloqueado por SSRF: {ip}"
        ));
    }
    Ok(trimmed.to_owned())
}

const fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_multicast(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommercialTtsKind {
    ElevenLabs,
    AzureSpeech,
    AmazonPolly,
    CustomRemote,
}

impl CommercialTtsKind {
    #[must_use]
    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "elevenlabs" => Some(Self::ElevenLabs),
            "azure_speech" => Some(Self::AzureSpeech),
            "amazon_polly" => Some(Self::AmazonPolly),
            "custom_remote_tts" => Some(Self::CustomRemote),
            _ => None,
        }
    }

    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::ElevenLabs => "elevenlabs",
            Self::AzureSpeech => "azure_speech",
            Self::AmazonPolly => "amazon_polly",
            Self::CustomRemote => "custom_remote_tts",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ElevenLabs => "ElevenLabs TTS (Commercial Opt-in)",
            Self::AzureSpeech => "Azure Speech TTS (Commercial Opt-in)",
            Self::AmazonPolly => "Amazon Polly TTS (Commercial Opt-in)",
            Self::CustomRemote => "Custom Remote HTTP TTS (Opt-in)",
        }
    }

    #[must_use]
    pub const fn default_endpoint(self) -> &'static str {
        match self {
            Self::ElevenLabs => "https://api.elevenlabs.io/v1/text-to-speech",
            Self::AzureSpeech => {
                "https://brazilsouth.tts.speech.microsoft.com/cognitiveservices/v1"
            }
            Self::AmazonPolly => "https://polly.sa-east-1.amazonaws.com/v1/speech",
            Self::CustomRemote => "",
        }
    }
}

/// Opt-in commercial / remote TTS adapter implementing [`TtsProvider`].
/// Never enabled by default; requires explicit opt-in, credentials, and SSRF-validated HTTPS URL.
#[derive(Debug, Clone)]
pub struct CommercialTtsAdapter {
    kind: CommercialTtsKind,
    config: CommercialTtsConfig,
}

impl CommercialTtsAdapter {
    #[must_use]
    pub fn new(kind: CommercialTtsKind, mut config: CommercialTtsConfig) -> Self {
        if config.endpoint_url.trim().is_empty() {
            kind.default_endpoint().clone_into(&mut config.endpoint_url);
        }
        Self { kind, config }
    }

    #[must_use]
    pub fn disabled(kind: CommercialTtsKind) -> Self {
        Self::new(kind, CommercialTtsConfig::default())
    }

    pub fn is_ready(&self) -> Result<(), String> {
        if !self.config.enabled {
            return Err(format!(
                "Provider comercial '{}' está desabilitado por padrão (opt-in explícito obrigatório)",
                self.kind.id()
            ));
        }
        validate_remote_tts_endpoint(&self.config.endpoint_url)?;
        let has_key = self
            .config
            .api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty());
        if !has_key && self.kind != CommercialTtsKind::CustomRemote {
            return Err(format!(
                "Credencial ausente para provider comercial '{}'",
                self.kind.id()
            ));
        }
        Ok(())
    }
}

impl TtsProvider for CommercialTtsAdapter {
    fn id(&self) -> &'static str {
        self.kind.id()
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: false,
            streaming: true,
            supports_custom_models: false,
            commercial_opt_in: true,
            languages: vec!["pt-BR".to_owned(), "en-US".to_owned(), "es-ES".to_owned()],
            sample_rates_hz: vec![16_000, 22_050, 24_000],
        }
    }

    fn health(&self) -> ProviderHealth {
        if !self.config.enabled {
            return ProviderHealth {
                provider_id: self.kind.id().to_owned(),
                display_name: self.kind.display_name().to_owned(),
                category: ProviderCategory::Tts,
                state: ProviderLifecycleState::Unavailable,
                capabilities: self.capabilities(),
                latency_ms: None,
                detail: Some(
                    "Desativado por padrão — clique no ícone de edição para ativar e configurar"
                        .to_owned(),
                ),
                last_error: None,
            };
        }
        let ready = self.is_ready();
        ProviderHealth {
            provider_id: self.kind.id().to_owned(),
            display_name: self.kind.display_name().to_owned(),
            category: ProviderCategory::Tts,
            state: match &ready {
                Ok(()) => ProviderLifecycleState::Configured,
                Err(_) => ProviderLifecycleState::Failed,
            },
            capabilities: self.capabilities(),
            latency_ms: None,
            detail: Some(match &ready {
                Ok(()) => format!("Ativado e configurado ({})", self.config.endpoint_url),
                Err(_) => "Ativado, mas faltam parâmetros obrigatórios".to_owned(),
            }),
            last_error: ready.err(),
        }
    }

    fn synthesize(&self, _req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
        self.is_ready()
            .map_err(|reason| VoiceError::recoverable(self.kind.id(), reason))?;
        Err(VoiceError::recoverable(
            self.kind.id(),
            format!(
                "Provider remoto '{}' configurado; configure fallback local (Piper) ou transporte HTTP dedicado para síntese remota",
                self.kind.id()
            ),
        ))
    }
}
