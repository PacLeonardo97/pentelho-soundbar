//! Opt-in commercial and custom remote `TtsProvider` adapters (Stage 8).
//!
//! All commercial/remote TTS providers are **disabled by default**, never required for core
//! offline operation, redact credentials in `Debug` output, and enforce HTTPS + SSRF protection.

use std::fmt;
use std::io::Write;
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

use uuid::Uuid;

use crate::domain::voice::engine::{
    AudioFormat, ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState,
    SynthesisRequest, SynthesisResult, TtsProvider, VoiceError,
};

const MAX_REMOTE_TTS_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB cap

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
    output_dir: PathBuf,
    allow_insecure_test_http: bool,
}

impl CommercialTtsAdapter {
    #[must_use]
    pub fn new(kind: CommercialTtsKind, mut config: CommercialTtsConfig) -> Self {
        if config.endpoint_url.trim().is_empty() {
            kind.default_endpoint().clone_into(&mut config.endpoint_url);
        }
        Self {
            kind,
            config,
            output_dir: std::env::temp_dir().join("soundbot-remote-tts"),
            allow_insecure_test_http: false,
        }
    }

    #[must_use]
    pub fn with_output_dir(mut self, output_dir: PathBuf) -> Self {
        self.output_dir = output_dir;
        self
    }

    /// Enables plain `http://127.0.0.1` loopback transport exclusively for automated tests
    /// against a local mock HTTP server. Production code must NEVER call this.
    #[must_use]
    pub const fn with_local_test_transport(mut self) -> Self {
        self.allow_insecure_test_http = true;
        self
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
        if !self.allow_insecure_test_http {
            validate_remote_tts_endpoint(&self.config.endpoint_url)?;
        } else if !self.config.endpoint_url.starts_with("http://127.0.0.1:")
            && !self.config.endpoint_url.starts_with("https://")
        {
            return Err("URL de teste deve usar http://127.0.0.1:<porta> ou https://".to_owned());
        }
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

    fn build_request_url(&self, req: &SynthesisRequest) -> String {
        let base = self.config.endpoint_url.trim().trim_end_matches('/');
        match self.kind {
            CommercialTtsKind::ElevenLabs => {
                let voice = self
                    .config
                    .voice_id
                    .as_deref()
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| (!req.voice.trim().is_empty()).then_some(req.voice.as_str()))
                    .unwrap_or("21m00Tcm4TlvDq8ikWAM");
                if base.ends_with(voice) {
                    base.to_owned()
                } else {
                    format!("{base}/{voice}")
                }
            }
            CommercialTtsKind::AzureSpeech
            | CommercialTtsKind::AmazonPolly
            | CommercialTtsKind::CustomRemote => base.to_owned(),
        }
    }

    fn build_headers_and_body(&self, req: &SynthesisRequest) -> (Vec<(String, String)>, String) {
        let mut headers = Vec::new();
        let api_key = self.config.api_key.as_deref().unwrap_or("").trim();
        let voice = self
            .config
            .voice_id
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| (!req.voice.trim().is_empty()).then_some(req.voice.as_str()))
            .unwrap_or("pt-BR-FranciscaNeural");

        match self.kind {
            CommercialTtsKind::ElevenLabs => {
                if !api_key.is_empty() {
                    headers.push(("xi-api-key".to_owned(), api_key.to_owned()));
                }
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                headers.push(("Accept".to_owned(), "audio/wav".to_owned()));
                let body = serde_json::json!({
                    "text": req.text,
                    "model_id": if req.model_id.trim().is_empty() { "eleven_multilingual_v2" } else { &req.model_id }
                })
                .to_string();
                (headers, body)
            }
            CommercialTtsKind::AzureSpeech => {
                if !api_key.is_empty() {
                    headers.push(("Ocp-Apim-Subscription-Key".to_owned(), api_key.to_owned()));
                }
                headers.push(("Content-Type".to_owned(), "application/ssml+xml".to_owned()));
                headers.push((
                    "X-Microsoft-OutputFormat".to_owned(),
                    "riff-24khz-16bit-mono-pcm".to_owned(),
                ));
                let escaped_text = escape_xml(&req.text);
                let lang = if req.language.trim().is_empty() {
                    "pt-BR"
                } else {
                    req.language.trim()
                };
                let body = format!(
                    "<speak version='1.0' xml:lang='{lang}'><voice name='{voice}'>{escaped_text}</voice></speak>"
                );
                (headers, body)
            }
            CommercialTtsKind::AmazonPolly => {
                if !api_key.is_empty() {
                    headers.push(("Authorization".to_owned(), format!("Bearer {api_key}")));
                }
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                let body = serde_json::json!({
                    "OutputFormat": "pcm",
                    "SampleRate": "16000",
                    "Text": req.text,
                    "VoiceId": voice,
                    "LanguageCode": if req.language.trim().is_empty() { "pt-BR" } else { &req.language }
                })
                .to_string();
                (headers, body)
            }
            CommercialTtsKind::CustomRemote => {
                if !api_key.is_empty() {
                    headers.push(("Authorization".to_owned(), format!("Bearer {api_key}")));
                }
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                headers.push(("Accept".to_owned(), "audio/wav".to_owned()));
                let body = serde_json::json!({
                    "text": req.text,
                    "voice": voice,
                    "language": req.language,
                    "speed": req.speed,
                    "volume": req.volume
                })
                .to_string();
                (headers, body)
            }
        }
    }
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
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

    #[allow(clippy::too_many_lines)]
    fn synthesize(&self, req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
        self.is_ready()
            .map_err(|reason| VoiceError::recoverable(self.kind.id(), reason))?;
        if req.text.trim().is_empty() {
            return Err(VoiceError::recoverable(
                self.kind.id(),
                "Texto TTS não pode ser vazio",
            ));
        }

        let started = Instant::now();
        std::fs::create_dir_all(&self.output_dir).map_err(|err| {
            VoiceError::recoverable(
                self.kind.id(),
                format!("Falha ao preparar diretório TTS remoto: {err}"),
            )
        })?;
        let out_wav =
            self.output_dir
                .join(format!("tts-{}-{}.wav", self.kind.id(), Uuid::new_v4()));

        let url = self.build_request_url(req);
        let (headers, body) = self.build_headers_and_body(req);
        let timeout_secs = (self.config.timeout_ms.clamp(1_000, 30_000)).div_ceil(1_000);

        // Pass sensitive headers through curl `--config -` on stdin so API keys never appear in `ps`.
        let mut curl_cfg = String::new();
        for (k, v) in &headers {
            use std::fmt::Write as _;
            let safe_v = v.replace(['"', '\r', '\n'], "");
            let _ = writeln!(curl_cfg, "header = \"{k}: {safe_v}\"");
        }

        let mut cmd = Command::new("curl");
        cmd.args([
            "--silent",
            "--show-error",
            "--fail",
            "--max-time",
            &timeout_secs.to_string(),
            "--max-filesize",
            &MAX_REMOTE_TTS_BYTES.to_string(),
            "--request",
            "POST",
            "--config",
            "-",
            "--data-binary",
            &body,
            "--output",
        ])
        .arg(&out_wav)
        .arg(&url)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

        if !self.allow_insecure_test_http {
            cmd.args(["--proto", "=https", "--proto-redir", "=https"]);
        }

        let mut child = cmd.spawn().map_err(|err| {
            VoiceError::recoverable(
                self.kind.id(),
                format!("Falha ao iniciar cliente HTTP (curl) para TTS remoto: {err}"),
            )
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(curl_cfg.as_bytes());
        }
        let output = child.wait_with_output().map_err(|err| {
            let _ = std::fs::remove_file(&out_wav);
            VoiceError::recoverable(
                self.kind.id(),
                format!("Falha aguardando resposta do TTS remoto: {err}"),
            )
        })?;

        if !output.status.success() {
            let _ = std::fs::remove_file(&out_wav);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let sanitized = stderr.lines().next().unwrap_or("erro HTTP").trim();
            return Err(VoiceError::recoverable(
                self.kind.id(),
                format!(
                    "TTS remoto '{}' retornou erro HTTP ({}): {sanitized}",
                    self.kind.id(),
                    output.status
                ),
            ));
        }

        let size = std::fs::metadata(&out_wav).map_or(0, |m| m.len());
        if size < 44 {
            let _ = std::fs::remove_file(&out_wav);
            return Err(VoiceError::recoverable(
                self.kind.id(),
                format!(
                    "TTS remoto '{}' retornou áudio vazio ou inválido ({size} bytes)",
                    self.kind.id()
                ),
            ));
        }

        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        Ok(SynthesisResult {
            provider_id: self.kind.id().to_owned(),
            wav_path: out_wav,
            format: AudioFormat {
                sample_rate_hz: 24_000,
                channels: 1,
                bits_per_sample: 16,
            },
            latency_ms,
            cache_hit: false,
        })
    }
}
