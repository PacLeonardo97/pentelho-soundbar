//! Consumer policy and error mapping around shared `StreamForge` process pools.
use crate::shared::error::{AppError, AppResult};
use std::sync::OnceLock;
use std::time::Duration;
use streamforge_rs::{
    Error,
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
    match error {
        Error::Timeout => AppError::bad_request("Media operation timed out"),
        Error::Cancelled => AppError::conflict("Media operation cancelled"),
        Error::Exhausted(_) | Error::Invalid(_) | Error::Provider(_) => {
            AppError::bad_request("Invalid media or media resource limit exceeded")
        }
        Error::Io(ref error) if error.kind() == std::io::ErrorKind::NotFound => {
            AppError::service_unavailable("Media input or executable was not found")
        }
        Error::Io(error) => AppError::Io(error),
        _ => AppError::service_unavailable("Media operation failed"),
    }
}
