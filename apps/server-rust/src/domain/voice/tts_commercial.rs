//! Opt-in commercial and custom remote `TtsProvider` adapters (Stage 8).
//!
//! All commercial/remote TTS providers are **disabled by default**, never required for core
//! offline operation, redact credentials in `Debug` output, and enforce HTTPS + SSRF protection.

use std::fmt;
use std::fmt::Write as _;
use std::io::Write;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use std::time::Instant;

use uuid::Uuid;

use crate::domain::voice::engine::{
    AudioFormat, ProviderCapabilities, ProviderCategory, ProviderHealth, ProviderLifecycleState,
    SynthesisRequest, SynthesisResult, TtsProvider, VoiceError,
};

const MAX_REMOTE_TTS_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB cap

/// Stored as one opaque credential in the existing secret-only configuration field.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PollyCredentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
}

impl PollyCredentials {
    fn parse(raw: &str) -> Result<Self, String> {
        let credentials: Self = serde_json::from_str(raw).map_err(|_| {
            "Informe Access Key ID e Secret Access Key válidos para o Amazon Polly".to_owned()
        })?;
        if credentials.access_key_id.trim().is_empty()
            || credentials.secret_access_key.trim().is_empty()
            || credentials.access_key_id.contains([':', '\r', '\n'])
            || credentials.secret_access_key.contains(['\r', '\n'])
            || credentials
                .session_token
                .as_ref()
                .is_some_and(|s| s.contains(['\r', '\n']))
        {
            return Err("Credenciais AWS inválidas".to_owned());
        }
        Ok(credentials)
    }
}

pub fn validate_polly_credentials(raw: &str) -> Result<(), String> {
    PollyCredentials::parse(raw).map(|_| ())
}

fn curl_config_value(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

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
            .field("endpoint_url", &"[REDACTED]")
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
    let uri: axum::http::Uri = trimmed
        .parse()
        .map_err(|_| "URL remota TTS inválida".to_owned())?;
    if uri.scheme_str() != Some("https") {
        return Err("URL remota TTS deve usar HTTPS".to_owned());
    }
    let authority = uri
        .authority()
        .ok_or_else(|| "URL remota TTS sem host".to_owned())?;
    if authority.as_str().contains('@') || trimmed.contains(['#', '\\']) {
        return Err("URL remota TTS inválida".to_owned());
    }
    let host = uri
        .host()
        .unwrap_or("")
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || matches!(host.rsplit('.').next(), Some("local" | "internal"))
    {
        return Err("Host local/interno bloqueado por SSRF".to_owned());
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && !crate::shared::security::is_public_ip(ip)
    {
        return Err("Endereço IP privado/local bloqueado por SSRF".to_owned());
    }
    Ok(trimmed.to_owned())
}

static DNS_ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct DnsAdmission;
impl Drop for DnsAdmission {
    fn drop(&mut self) {
        DNS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn approved_dns_destination(addresses: &[SocketAddr]) -> Result<SocketAddr, String> {
    if addresses.is_empty()
        || addresses.len() > 16
        || addresses
            .iter()
            .any(|addr| !crate::shared::security::is_public_ip(addr.ip()))
    {
        return Err("Destino DNS privado, inválido ou excessivo bloqueado por SSRF".to_owned());
    }
    Ok(addresses[0])
}

fn resolve_remote_destination(
    host: String,
    port: u16,
    timeout: Duration,
) -> Result<SocketAddr, String> {
    DNS_ACTIVE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |active| {
            (active < 4).then_some(active + 1)
        })
        .map_err(|_| "Fila DNS ocupada; tente novamente".to_owned())?;
    let admission = DnsAdmission;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("voice-remote-dns".to_owned())
        .spawn(move || {
            let _admission = admission;
            let result = (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|_| "Falha de conexão: resolução DNS indisponível".to_owned())
                .and_then(|resolved| {
                    approved_dns_destination(&resolved.take(17).collect::<Vec<_>>())
                });
            let _ = tx.send(result);
        })
        .map_err(|_| "Falha ao iniciar resolução DNS".to_owned())?;
    rx.recv_timeout(timeout)
        .map_err(|_| "Timeout na resolução DNS".to_owned())?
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
        if self.kind == CommercialTtsKind::AmazonPolly {
            validate_polly_credentials(self.config.api_key.as_deref().unwrap_or(""))?;
        }
        Ok(())
    }

    fn build_request_url(&self, req: &SynthesisRequest) -> String {
        let base = self.config.endpoint_url.trim().trim_end_matches('/');
        match self.kind {
            CommercialTtsKind::ElevenLabs => {
                let voice = (!req.voice.trim().is_empty())
                    .then_some(req.voice.trim())
                    .or_else(|| {
                        self.config
                            .voice_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                    })
                    .unwrap_or("21m00Tcm4TlvDq8ikWAM");
                let path_url = if base.ends_with(voice) {
                    base.to_owned()
                } else {
                    format!("{base}/{voice}")
                };
                if path_url.contains("output_format=") {
                    path_url
                } else if path_url.contains('?') {
                    format!("{path_url}&output_format=pcm_22050")
                } else {
                    format!("{path_url}?output_format=pcm_22050")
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
        let voice = (!req.voice.trim().is_empty())
            .then_some(req.voice.trim())
            .or_else(|| {
                self.config
                    .voice_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
            })
            .unwrap_or("pt-BR-FranciscaNeural");

        match self.kind {
            CommercialTtsKind::ElevenLabs => {
                if !api_key.is_empty() {
                    headers.push(("xi-api-key".to_owned(), api_key.to_owned()));
                }
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                let body = serde_json::json!({
                    "text": req.text,
                    "model_id": if req.model_id.trim().is_empty() { "eleven_flash_v2_5" } else { req.model_id.trim() },
                    "voice_settings": { "speed": req.speed.clamp(0.7, 1.2) }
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
                    "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='{}'><voice name='{}'><prosody rate='{:+.0}%'>{escaped_text}</prosody></voice></speak>",
                    escape_xml(lang),
                    escape_xml(voice),
                    (req.speed.clamp(0.5, 2.0) - 1.0) * 100.0
                );
                (headers, body)
            }
            CommercialTtsKind::AmazonPolly => {
                if let Ok(credentials) = PollyCredentials::parse(api_key)
                    && let Some(token) = credentials.session_token
                {
                    headers.push(("X-Amz-Security-Token".to_owned(), token));
                }
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
                let mut body = serde_json::json!({
                    "OutputFormat": "pcm",
                    "SampleRate": "16000",
                    "Text": req.text,
                    "VoiceId": voice,
                    "LanguageCode": if req.language.trim().is_empty() { "pt-BR" } else { &req.language }
                });
                if matches!(
                    req.model_id.as_str(),
                    "standard" | "neural" | "long-form" | "generative"
                ) {
                    body["Engine"] = serde_json::json!(req.model_id);
                }
                (headers, body.to_string())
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
                Ok(()) => "Ativado e configurado".to_owned(),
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

        // Pass sensitive headers through curl `--config -` on stdin so API keys never appear in `ps`.
        let mut curl_cfg = String::new();
        for (k, v) in &headers {
            let safe_v = curl_config_value(&v.replace(['\r', '\n'], ""));
            let _ = writeln!(curl_cfg, "header = \"{k}: {safe_v}\"");
        }
        let _ = writeln!(
            curl_cfg,
            "url = \"{}\"\ndata-binary = \"{}\"",
            curl_config_value(&url),
            curl_config_value(&body)
        );
        let credentials = if self.kind == CommercialTtsKind::AmazonPolly {
            let credentials = PollyCredentials::parse(self.config.api_key.as_deref().unwrap_or(""))
                .map_err(|reason| VoiceError::recoverable(self.kind.id(), reason))?;
            let region = self
                .config
                .region
                .as_deref()
                .filter(|r| !r.is_empty())
                .unwrap_or("sa-east-1");
            if !region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err(VoiceError::recoverable(
                    self.kind.id(),
                    "Região AWS inválida",
                ));
            }
            let _ = writeln!(
                curl_cfg,
                "aws-sigv4 = \"aws:amz:{region}:polly\"\nuser = \"{}\"",
                curl_config_value(&format!(
                    "{}:{}",
                    credentials.access_key_id, credentials.secret_access_key
                ))
            );
            Some(credentials)
        } else {
            None
        };

        if !self.allow_insecure_test_http {
            let uri: axum::http::Uri = url
                .parse()
                .map_err(|_| VoiceError::recoverable(self.kind.id(), "URL remota TTS inválida"))?;
            let host = uri.host().unwrap_or("").trim_matches(['[', ']']);
            let port = uri.port_u16().unwrap_or(443);
            if host.parse::<IpAddr>().is_err() {
                let destination = resolve_remote_destination(
                    host.to_owned(),
                    port,
                    Duration::from_millis(self.config.timeout_ms.clamp(1_000, 30_000)),
                )
                .map_err(|reason| VoiceError::recoverable(self.kind.id(), reason))?;
                let address = match destination.ip() {
                    IpAddr::V4(ip) => ip.to_string(),
                    IpAddr::V6(ip) => format!("[{ip}]"),
                };
                let _ = writeln!(curl_cfg, "resolve = \"{host}:{port}:{address}\"");
            }
        }
        let remaining = Duration::from_millis(self.config.timeout_ms.clamp(1_000, 30_000))
            .checked_sub(started.elapsed())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| {
                VoiceError::recoverable(self.kind.id(), "Timeout ao preparar requisição remota")
            })?;
        let timeout_secs = remaining.as_secs_f64();
        let mut cmd = Command::new("curl");
        cmd.args([
            "--disable",
            "--proxy",
            "",
            "--noproxy",
            "*",
            "--max-redirs",
            "0",
            "--silent",
            "--show-error",
            "--fail-with-body",
            "--write-out",
            "%{http_code}",
            "--max-time",
            &timeout_secs.to_string(),
            "--max-filesize",
            &MAX_REMOTE_TTS_BYTES.to_string(),
            "--request",
            "POST",
            "--config",
            "-",
            "--output",
        ])
        .arg(&out_wav)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        if !self.allow_insecure_test_http {
            cmd.args(["--proto", "=https", "--proto-redir", "=https"]);
        }

        let mut child = cmd.spawn().map_err(|err| {
            VoiceError::recoverable(
                self.kind.id(),
                format!("Binário curl indisponível para TTS remoto: {err}"),
            )
        })?;
        if let Some(mut stdin) = child.stdin.take()
            && stdin.write_all(curl_cfg.as_bytes()).is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(VoiceError::recoverable(
                self.kind.id(),
                "Falha ao enviar requisição ao curl",
            ));
        }
        let output = child.wait_with_output().map_err(|err| {
            let _ = std::fs::remove_file(&out_wav);
            VoiceError::recoverable(
                self.kind.id(),
                format!("Falha aguardando resposta do TTS remoto: {err}"),
            )
        })?;

        let http_status = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|status| *status >= 100);
        if !output.status.success() || http_status.is_some_and(|status| status >= 400) {
            let raw = std::fs::read(&out_wav).unwrap_or_default();
            let _ = std::fs::remove_file(&out_wav);
            let response_body = String::from_utf8_lossy(&raw);
            let error = VoiceError::remote(
                self.kind.id(),
                http_status,
                output.status.code(),
                &response_body,
                &[
                    self.config.api_key.as_deref().unwrap_or(""),
                    &req.text,
                    credentials
                        .as_ref()
                        .map_or("", |c| c.access_key_id.as_str()),
                    credentials
                        .as_ref()
                        .map_or("", |c| c.secret_access_key.as_str()),
                    credentials
                        .as_ref()
                        .and_then(|c| c.session_token.as_deref())
                        .unwrap_or(""),
                ],
            )
            .context("tts", Some(&req.model_id), Some(&req.voice));
            tracing::warn!(target: "soundbot::voice::diagnostic", correlation_id = %error.correlation_id,
                provider = %error.provider, code = %error.code, http_status = ?error.http_status,
                "remote voice provider failed");
            return Err(error);
        }

        let raw_audio = std::fs::read(&out_wav).map_err(|err| {
            let _ = std::fs::remove_file(&out_wav);
            VoiceError::recoverable(
                self.kind.id(),
                format!(
                    "Falha ao ler áudio retornado por '{}': {err}",
                    self.kind.id()
                ),
            )
        })?;
        let Ok((wav_bytes, format)) = normalize_remote_audio_to_wav(self.kind, &raw_audio) else {
            let _ = std::fs::remove_file(&out_wav);
            return Err(VoiceError::remote(
                self.kind.id(),
                http_status,
                output.status.code(),
                &String::from_utf8_lossy(&raw_audio),
                &[self.config.api_key.as_deref().unwrap_or(""), &req.text],
            )
            .context("tts", Some(&req.model_id), Some(&req.voice)));
        };
        if wav_bytes.len() != raw_audio.len()
            && let Err(err) = std::fs::write(&out_wav, &wav_bytes)
        {
            let _ = std::fs::remove_file(&out_wav);
            return Err(VoiceError::recoverable(
                self.kind.id(),
                format!("Falha ao gravar WAV convertido: {err}"),
            ));
        }

        let latency_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        Ok(SynthesisResult {
            provider_id: self.kind.id().to_owned(),
            wav_path: out_wav,
            format,
            latency_ms,
            cache_hit: false,
        })
    }
}

/// Validates audio bytes returned by a remote TTS provider and converts raw 16-bit mono PCM
/// (e.g. `ElevenLabs` `pcm_22050` or Amazon Polly `pcm` 16 kHz) into a standard RIFF/WAV file
/// suitable for both browser `<audio>` preview and `TeamSpeak` Opus streaming.
pub fn normalize_remote_audio_to_wav(
    kind: CommercialTtsKind,
    raw: &[u8],
) -> Result<(Vec<u8>, AudioFormat), VoiceError> {
    if raw.len() < 44 {
        return Err(VoiceError::recoverable(
            kind.id(),
            format!(
                "TTS remoto '{}' retornou áudio vazio ou inválido ({} bytes)",
                kind.id(),
                raw.len()
            ),
        ));
    }

    // Reject JSON/HTML error payloads masquerading as 200 OK responses.
    let trimmed_start = raw.iter().copied().find(|b| !b.is_ascii_whitespace());
    if matches!(trimmed_start, Some(b'{' | b'[' | b'<')) {
        return Err(VoiceError::recoverable(
            kind.id(),
            format!(
                "TTS remoto '{}' retornou texto/JSON/HTML em vez de áudio válido",
                kind.id()
            ),
        ));
    }

    // 1. Already a valid RIFF/WAVE container (Azure Speech, Custom Remote, or WAV proxy).
    if raw.len() >= 44 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WAVE" {
        let channels = u8::try_from(u16::from_le_bytes([raw[22], raw[23]]))
            .unwrap_or(1)
            .max(1);
        let sample_rate_hz = u32::from_le_bytes([raw[24], raw[25], raw[26], raw[27]]).max(8_000);
        let bits_per_sample = u8::try_from(u16::from_le_bytes([raw[34], raw[35]]))
            .unwrap_or(16)
            .max(16);
        return Ok((
            raw.to_vec(),
            AudioFormat {
                sample_rate_hz,
                channels,
                bits_per_sample,
            },
        ));
    }

    // 2. Reject compressed formats (MP3/OGG/FLAC) explicitly so unplayable bytes never reach playback.
    let is_mp3 = raw.starts_with(b"ID3") || (raw[0] == 0xFF && (raw[1] & 0xE0) == 0xE0);
    if is_mp3 || raw.starts_with(b"OggS") || raw.starts_with(b"fLaC") {
        return Err(VoiceError::recoverable(
            kind.id(),
            format!(
                "TTS remoto '{}' retornou áudio comprimido não suportado diretamente; configure saída WAV ou PCM 16-bit",
                kind.id()
            ),
        ));
    }

    // 3. Raw signed 16-bit little-endian mono PCM (ElevenLabs `pcm_22050`, Amazon Polly `pcm` 16 kHz).
    let pcm_sample_rate = match kind {
        CommercialTtsKind::ElevenLabs => Some(22_050u32),
        CommercialTtsKind::AmazonPolly => Some(16_000u32),
        CommercialTtsKind::AzureSpeech | CommercialTtsKind::CustomRemote => None,
    };
    if let Some(sample_rate_hz) = pcm_sample_rate {
        let aligned_len = raw.len() & !1;
        if aligned_len < 320 {
            return Err(VoiceError::recoverable(
                kind.id(),
                format!("Áudio PCM retornado por '{}' é curto demais", kind.id()),
            ));
        }
        let wav = wrap_pcm16_mono_as_wav(&raw[..aligned_len], sample_rate_hz);
        return Ok((
            wav,
            AudioFormat {
                sample_rate_hz,
                channels: 1,
                bits_per_sample: 16,
            },
        ));
    }

    Err(VoiceError::recoverable(
        kind.id(),
        format!(
            "TTS remoto '{}' retornou formato de áudio desconhecido (esperado RIFF/WAVE)",
            kind.id()
        ),
    ))
}

#[must_use]
pub fn wrap_pcm16_mono_as_wav(pcm_le_bytes: &[u8], sample_rate_hz: u32) -> Vec<u8> {
    let data_len = u32::try_from(pcm_le_bytes.len()).unwrap_or(u32::MAX - 36);
    let riff_len = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate_hz.saturating_mul(2);
    let mut wav = Vec::with_capacity(44 + pcm_le_bytes.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate_hz.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm_le_bytes[..data_len as usize]);
    wav
}

#[cfg(test)]
mod security_tests {
    use super::{approved_dns_destination, validate_remote_tts_endpoint};

    #[test]
    fn dns_pinning_rejects_mixed_private_and_public_answers() {
        let public = "1.1.1.1:443".parse().unwrap();
        for private in [
            "127.0.0.1:443",
            "10.0.0.1:443",
            "100.64.0.1:443",
            "[fd00::1]:443",
            "[fe80::1]:443",
            "[::ffff:127.0.0.1]:443",
        ] {
            assert!(approved_dns_destination(&[public, private.parse().unwrap()]).is_err());
        }
        assert_eq!(approved_dns_destination(&[public]).unwrap(), public);
        assert!(approved_dns_destination(&[]).is_err());
    }

    #[test]
    fn endpoint_validation_rejects_local_ipv6_credentials_and_ambiguous_urls() {
        for endpoint in [
            "https://[fd00::1]/tts",
            "https://[fe80::1]/tts",
            "https://[::ffff:127.0.0.1]/tts",
            "https://100.64.0.1/tts",
            "https://user:password@example.com/tts",
            "https://example.com/tts#fragment",
            "https://example.com\\@127.0.0.1/tts",
        ] {
            assert!(
                validate_remote_tts_endpoint(endpoint).is_err(),
                "{endpoint}"
            );
        }
        assert!(
            validate_remote_tts_endpoint("https://api.elevenlabs.io/v1/text-to-speech").is_ok()
        );
    }
}
