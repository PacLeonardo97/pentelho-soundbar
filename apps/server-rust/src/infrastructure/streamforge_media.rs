//! Consumer policy and error mapping around shared `StreamForge` process pools.
use crate::shared::error::{AppError, AppResult};
use std::sync::OnceLock;
use std::time::Duration;
use streamforge_rs::{
    Error, FailureCategory,
    ffmpeg::{Config, Ffmpeg},
};

static AUDIO: OnceLock<Result<Ffmpeg, Error>> = OnceLock::new();
static AUDIO_LIVE: OnceLock<Result<Ffmpeg, Error>> = OnceLock::new();
static VIDEO: OnceLock<Result<Ffmpeg, Error>> = OnceLock::new();

fn pool(
    storage: &'static OnceLock<Result<Ffmpeg, Error>>,
    seconds: u64,
    processes: usize,
) -> AppResult<&'static Ffmpeg> {
    storage
        .get_or_init(|| {
            Ffmpeg::new(Config {
                timeout: Duration::from_secs(seconds),
                stdout_bytes: 262_144,
                processes,
                ..Config::default()
            })
        })
        .as_ref()
        .map_err(|_| AppError::internal("Invalid media process policy"))
}
pub fn audio() -> AppResult<&'static Ffmpeg> {
    pool(&AUDIO, 15, 2)
}
pub fn audio_live() -> AppResult<&'static Ffmpeg> {
    pool(&AUDIO_LIVE, 60, 4)
}
pub fn video() -> AppResult<&'static Ffmpeg> {
    pool(&VIDEO, 20, 4)
}
pub fn media_error(error: Error) -> AppError {
    let category = FailureCategory::from_error(&error);
    tracing::warn!(
        target: "soundbot::media::streamforge",
        ?category,
        "StreamForge media operation failed"
    );
    match category {
        FailureCategory::Timeout => AppError::bad_request("Media operation timed out"),
        FailureCategory::Cancelled => AppError::conflict("Media operation cancelled"),
        FailureCategory::Exhausted | FailureCategory::Invalid | FailureCategory::Provider => {
            AppError::bad_request("Invalid media or media resource limit exceeded")
        }
        FailureCategory::Io => match error {
            Error::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::NotFound => {
                AppError::service_unavailable("Media input or executable was not found")
            }
            Error::Io(io_err) => AppError::Io(io_err),
            _ => AppError::service_unavailable("Media I/O operation failed"),
        },
        _ => AppError::service_unavailable("Media operation failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[test]
    fn media_error_maps_streamforge_failure_categories() {
        assert!(matches!(
            media_error(Error::Timeout),
            AppError::Http {
                status: StatusCode::BAD_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            media_error(Error::Cancelled),
            AppError::Http {
                status: StatusCode::CONFLICT,
                ..
            }
        ));
        assert!(matches!(
            media_error(Error::Exhausted("ffmpeg")),
            AppError::Http {
                status: StatusCode::BAD_REQUEST,
                ..
            }
        ));
        assert!(matches!(
            media_error(Error::Unsupported("native")),
            AppError::Http {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            }
        ));
        assert!(matches!(
            media_error(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "missing"
            ))),
            AppError::Http {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            }
        ));
    }
}
