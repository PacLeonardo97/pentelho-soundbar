use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use thiserror::Error;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Box<crate::domain::voice::engine::VoiceError>>,
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    Voice(Box<crate::domain::voice::engine::VoiceError>),

    #[error("{message}")]
    Http { status: StatusCode, message: String },

    #[error("Erro interno do banco de dados")]
    Database(#[from] rusqlite::Error),

    #[error("Falha de E/S no armazenamento")]
    Io(#[from] std::io::Error),

    #[error("Dados JSON inválidos")]
    Json(#[from] serde_json::Error),
}

impl AppError {
    pub fn into_voice_error(
        self,
        provider: &str,
        category: &str,
        model: Option<&str>,
        voice: Option<&str>,
    ) -> crate::domain::voice::engine::VoiceError {
        let error = match self {
            Self::Voice(error) => *error,
            other => {
                crate::domain::voice::engine::VoiceError::recoverable(provider, other.to_string())
            }
        };
        error.context(category, model, voice)
    }

    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self::Http {
            status,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(StatusCode::PAYLOAD_TOO_LARGE, message)
    }

    pub fn unprocessable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }

    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::Http { status, .. } => *status,
            Self::Voice(_) => StatusCode::SERVICE_UNAVAILABLE,
            Self::Json(_) => StatusCode::BAD_REQUEST,
            Self::Database(_) | Self::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let message = match &self {
            Self::Http { message, .. } => message.clone(),
            Self::Voice(err) => err.message.clone(),
            Self::Json(err) => format!("JSON inválido: {err}"),
            Self::Database(err) => {
                tracing::error!(error = %err, "sqlite error");
                "Erro interno no banco de dados".to_owned()
            }
            Self::Io(err) => {
                tracing::error!(error = %err, "filesystem error");
                "Falha no armazenamento".to_owned()
            }
        };

        let diagnostic = if let Self::Voice(err) = self {
            tracing::warn!(target: "soundbot::voice::diagnostic", correlation_id = %err.correlation_id, provider = %err.provider, code = %err.code, http_status = ?err.http_status, details = %err.technical_details, "voice operation failed");
            Some(err)
        } else {
            None
        };
        (
            status,
            Json(ErrorBody {
                error: message,
                diagnostic,
            }),
        )
            .into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;

impl From<crate::domain::voice::engine::VoiceError> for AppError {
    fn from(error: crate::domain::voice::engine::VoiceError) -> Self {
        Self::Voice(Box::new(error))
    }
}
