//! Shared, transport-independent diagnostic contract. Never attach audio or transcripts.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::contracts::VoiceErrorKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceError {
    pub provider: String,
    pub kind: VoiceErrorKind,
    pub message: String,
    #[serde(flatten)]
    pub diagnostic: Box<VoiceDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDiagnostic {
    pub category: String,
    pub model: Option<String>,
    pub voice: Option<String>,
    pub code: String,
    pub http_status: Option<u16>,
    pub provider_code: Option<String>,
    pub technical_details: String,
    #[serde(default)]
    pub response_body: Option<String>,
    pub possible_cause: String,
    pub recommended_action: String,
    pub recoverable: bool,
    pub correlation_id: String,
}

impl std::ops::Deref for VoiceError {
    type Target = VoiceDiagnostic;
    fn deref(&self) -> &Self::Target {
        &self.diagnostic
    }
}
impl std::ops::DerefMut for VoiceError {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.diagnostic
    }
}

impl VoiceError {
    #[must_use]
    pub fn recoverable(provider: impl Into<String>, details: impl Into<String>) -> Self {
        let raw = details.into();
        let (code, message, cause, action) = classify_local(&raw);
        let details = sanitize(&raw, &[]);
        Self {
            provider: sanitize(&provider.into(), &[]),
            kind: VoiceErrorKind::Recoverable,
            message: message.into(),
            diagnostic: Box::new(VoiceDiagnostic {
                category: "voice".into(),
                model: None,
                voice: None,
                code: code.into(),
                http_status: None,
                provider_code: None,
                technical_details: details,
                response_body: None,
                possible_cause: cause.into(),
                recommended_action: action.into(),
                recoverable: true,
                correlation_id: uuid::Uuid::new_v4().to_string(),
            }),
        }
    }

    #[must_use]
    pub fn fatal(provider: impl Into<String>, details: impl Into<String>) -> Self {
        let mut error = Self::recoverable(provider, details);
        error.kind = VoiceErrorKind::Fatal;
        error.recoverable = false;
        error
    }

    #[must_use]
    pub fn context(mut self, category: &str, model: Option<&str>, voice: Option<&str>) -> Self {
        self.category = sanitize(category, &[]);
        self.model = model.map(|s| sanitize(s, &[]));
        self.voice = voice.map(|s| sanitize(s, &[]));
        self
    }

    /// Status is captured separately from curl's process exit code. Only API diagnostic
    /// fields are retained: providers may echo credentials, input text or personal data.
    #[must_use]
    pub fn remote(
        provider: &str,
        status: Option<u16>,
        exit: Option<i32>,
        body: &str,
        secrets: &[&str],
    ) -> Self {
        let (code, message, action, retry) = classify_remote(status, exit);
        let mut error = Self::recoverable(provider, "");
        error.code = code.into();
        error.message = message.into();
        error.http_status = status;
        error.recoverable = retry;
        error.kind = if retry {
            VoiceErrorKind::Recoverable
        } else {
            VoiceErrorKind::Fatal
        };
        error.recommended_action = action.into();
        error.possible_cause = "A configuração, a disponibilidade ou as restrições da conta podem explicar a falha; confira o diagnóstico do provider.".into();
        error.response_body = Some(sanitized_response_body(body, secrets));
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(body) {
            let code = [
                "/detail/status",
                "/error/code",
                "/code",
                "/__type",
                "/Code",
                "/error/type",
            ]
            .iter()
            .find_map(|path| value.pointer(path).and_then(serde_json::Value::as_str));
            let message = [
                "/detail/message",
                "/error/message",
                "/message",
                "/Message",
                "/detail",
                "/error",
            ]
            .iter()
            .find_map(|path| value.pointer(path).and_then(serde_json::Value::as_str));
            error.provider_code = code.map(|s| sanitize_code(s, secrets));
            error.technical_details = serde_json::json!({
                "code": error.provider_code, "message": message.map(|s| sanitize(s, secrets)),
                "httpStatus": status, "transportExitCode": exit,
            })
            .to_string();
        } else {
            error.technical_details = format!(
                "HTTP {status:?}; curl exit {exit:?}; corpo não JSON sanitizado ({} bytes)",
                body.len()
            );
        }
        error
    }
}

impl std::fmt::Display for VoiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{}:{}; {}] {}",
            self.provider, self.code, self.correlation_id, self.message
        )
    }
}
impl std::error::Error for VoiceError {}

/// Conservative redaction for untrusted diagnostic text. Known secrets and input text
/// are removed before truncation; header/credential lines and URLs are never returned.
#[must_use]
pub fn sanitize(raw: &str, secrets: &[&str]) -> String {
    redact_text(raw, secrets)
        .lines()
        .take(8)
        .map(|line| line.chars().take(2048).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn redact_text(raw: &str, secrets: &[&str]) -> String {
    let mut text = raw.to_owned();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        text = text.replace(secret, "[REDACTED]");
        let escaped_xml = secret
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;");
        text = text.replace(&escaped_xml, "[REDACTED]");
        if let Ok(escaped_json) = serde_json::to_string(secret) {
            text = text.replace(&escaped_json[1..escaped_json.len() - 1], "[REDACTED]");
        }
    }
    text.lines()
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "authorization",
                "api_key",
                "api-key",
                "apikey",
                "token",
                "password",
                "secret",
                "credential",
                "subscription-key",
                "cookie",
                "bearer ",
                "https://",
                "http://",
                "transcript",
                "input_text",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                "[REDACTED]".to_owned()
            } else {
                line.chars().filter(|c| !c.is_control()).collect()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

type LocalClassification = (
    &'static [&'static str],
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn classify_local(details: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    let text = details.to_lowercase();
    if text.contains("falha de persistência") {
        return (
            "persistence_failed",
            "Não foi possível salvar a configuração do modelo.",
            "O banco de dados pode estar indisponível ou sem permissão de escrita.",
            "Confira o banco de dados e tente novamente; a seleção anterior foi preservada.",
        );
    }
    if text.contains("provider ocupado") {
        return (
            "resource_busy",
            "O provider de voz já está processando outra solicitação.",
            "Há outra operação em andamento neste provider.",
            "Aguarde a operação atual e tente novamente.",
        );
    }
    if (text.contains("modelo") || text.contains("model"))
        && [
            "not found",
            "no such file",
            "não encontrado",
            "não existe",
            "não registrado",
            "ausente",
            "missing",
            "não instalado",
        ]
        .iter()
        .any(|s| text.contains(s))
    {
        return (
            "model_not_found",
            "O modelo solicitado não foi encontrado.",
            "O modelo pode não estar instalado ou registrado.",
            "Instale o modelo e confira seu identificador.",
        );
    }
    for (patterns, code, message, cause, action) in LOCAL_ERRORS {
        if patterns.iter().any(|s| text.contains(s)) {
            return (code, message, cause, action);
        }
    }
    (
        "inference_failed",
        "Não foi possível concluir o processamento de voz.",
        "O provider pode ter falhado durante a inferência.",
        "Confira o diagnóstico e consulte os logs pelo identificador de correlação.",
    )
}

fn classify_remote(
    status: Option<u16>,
    exit: Option<i32>,
) -> (&'static str, &'static str, &'static str, bool) {
    match status {
        Some(400 | 422) => (
            "invalid_request",
            "O provider rejeitou os parâmetros da solicitação.",
            "Confira o modelo, a voz e os parâmetros configurados.",
            false,
        ),
        Some(401) => (
            "authentication_failed",
            "O provider recusou a autenticação.",
            "Confira a credencial nos ajustes do provider.",
            false,
        ),
        Some(402) => (
            "payment_required",
            "O provider exige créditos ou pagamento.",
            "Confira o saldo e o plano na conta do provider.",
            false,
        ),
        Some(403) => (
            "access_denied",
            "O provider negou acesso ao recurso.",
            "Confira as permissões da conta, do modelo e da voz.",
            false,
        ),
        Some(404) => (
            "remote_not_found",
            "O recurso solicitado não foi encontrado no provider.",
            "Confira o endpoint, o identificador do modelo e da voz.",
            false,
        ),
        Some(429) => (
            "rate_limited",
            "O limite de solicitações do provider foi atingido.",
            "Aguarde antes de tentar novamente e confira a cota.",
            true,
        ),
        Some(500..=599) => (
            "provider_unavailable",
            "O provider está temporariamente indisponível.",
            "Tente novamente mais tarde.",
            true,
        ),
        _ if exit == Some(28) => (
            "timeout",
            "O provider excedeu o tempo de resposta.",
            "Confira a conexão e o tempo limite configurado.",
            true,
        ),
        _ if matches!(exit, Some(5 | 6 | 7 | 35 | 52 | 56)) => (
            "connection_failed",
            "Não foi possível concluir a conexão com o provider.",
            "Confira a rede, o DNS e o certificado do endpoint.",
            true,
        ),
        _ => (
            "invalid_response",
            "O provider retornou uma resposta inválida.",
            "Confira a configuração e o formato de saída do provider.",
            true,
        ),
    }
}

const LOCAL_ERRORS: &[LocalClassification] = &[
    (
        &["timeout", "timed out", "tempo limite"],
        "timeout",
        "O processamento de voz excedeu o tempo limite.",
        "O modelo pode estar sobrecarregado.",
        "Confira os recursos disponíveis e o tempo limite.",
    ),
    (
        &[
            "sigill",
            "architecture",
            "arquitetura",
            "exec format",
            "illegal instruction",
        ],
        "architecture_incompatible",
        "O runtime de voz é incompatível com a arquitetura.",
        "O binário pode exigir instruções indisponíveis no processador.",
        "Use o runtime e o modelo compatíveis com a arquitetura do dispositivo.",
    ),
    (
        &[
            "out of memory",
            "cannot allocate",
            "memória insuficiente",
            "bad_alloc",
        ],
        "out_of_memory",
        "Não há memória suficiente para processar o modelo.",
        "O modelo pode exceder a memória disponível.",
        "Libere memória ou selecione um modelo menor.",
    ),
    (
        &[
            "sigsegv",
            "sigabrt",
            "sigkill",
            "worker",
            "subprocess",
            "signal",
        ],
        "worker_failed",
        "O processo de voz foi interrompido.",
        "Pode ter ocorrido uma falha nativa ou encerramento pelo sistema.",
        "Consulte os logs pelo identificador de correlação e confira os recursos do dispositivo.",
    ),
    (
        &[
            "binário",
            "binary",
            "dependency",
            "dependência",
            "libonnxruntime",
            "shared library",
        ],
        "dependency_missing",
        "Uma dependência do provider não está disponível.",
        "O executável ou biblioteca pode não estar instalado.",
        "Instale as dependências locais do provider e confira as permissões de execução.",
    ),
    (
        &[
            "corrupt",
            "corromp",
            "checksum",
            "invalid magic",
            "magic inválido",
            "formato inválido",
            "invalid model",
            "arquivo inválido",
        ],
        "model_invalid",
        "O modelo não pôde ser validado.",
        "O arquivo pode estar corrompido ou usar formato incompatível.",
        "Valide a integridade e reinstale uma versão compatível do modelo.",
    ),
    (
        &[
            "not found",
            "no such file",
            "não encontrado",
            "não existe",
            "ausente",
            "missing",
            "não instalado",
        ],
        "resource_missing",
        "Um recurso necessário para o provider não foi encontrado.",
        "O modelo ou uma dependência pode estar ausente.",
        "Confira a instalação do modelo e das dependências do provider.",
    ),
    (
        &["initializ", "inicializ", "load model", "carregar"],
        "initialization_failed",
        "Não foi possível inicializar o provider de voz.",
        "O runtime ou modelo pode estar mal configurado.",
        "Confira a instalação, a configuração e as permissões dos arquivos.",
    ),
];

fn sanitize_code(code: &str, secrets: &[&str]) -> String {
    if code.len() <= 128
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:#".contains(c))
        && !secrets
            .iter()
            .any(|secret| !secret.is_empty() && code.contains(secret))
    {
        code.to_owned()
    } else {
        "[REDACTED]".into()
    }
}

fn sanitized_response_body(body: &str, secrets: &[&str]) -> String {
    fn redact(value: &mut serde_json::Value, secrets: &[&str]) {
        match value {
            serde_json::Value::Object(object) => {
                for (key, value) in object {
                    let key = key.to_ascii_lowercase();
                    if [
                        "key",
                        "token",
                        "authorization",
                        "password",
                        "secret",
                        "credential",
                        "cookie",
                        "header",
                        "text",
                        "transcript",
                        "audio",
                        "email",
                        "user",
                        "request",
                        "ssml",
                    ]
                    .iter()
                    .any(|part| key.contains(part))
                    {
                        *value = serde_json::Value::String("[REDACTED]".into());
                    } else {
                        redact(value, secrets);
                    }
                }
            }
            serde_json::Value::Array(array) => {
                for item in array {
                    redact(item, secrets);
                }
            }
            serde_json::Value::String(text) => *text = redact_text(text, secrets),
            _ => {}
        }
    }
    if let Ok(mut value) = serde_json::from_str(body) {
        redact(&mut value, secrets);
        value.to_string()
    } else {
        redact_text(body, secrets)
    }
}
