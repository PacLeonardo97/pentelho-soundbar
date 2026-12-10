use std::future::Future;
use std::io::Write as _;
use std::sync::OnceLock;

use crate::app::AppState;

static NATIVE_LOG_HOOKS: OnceLock<()> = OnceLock::new();

/// Flushes both stdout and stderr so structured logs emitted right before a native FFI call
/// (such as `whisper.cpp` / `ggml`) remain visible even if the process terminates abruptly
/// via `SIGILL`, `SIGSEGV`, `SIGABRT`, or `SIGKILL`.
pub fn flush_stdio() {
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
}

/// Returns the Git commit SHA baked into the Docker image (or `"unknown"` in local builds).
#[must_use]
pub fn build_git_sha() -> String {
    std::env::var("BUILD_GIT_SHA")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Installs a global Rust panic hook that logs panics as structured `tracing::error!` events
/// with location, thread name, payload, and captured backtrace, then flushes stdio.
pub fn install_global_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let location = info.location().map_or_else(
            || "unknown".to_owned(),
            |l| format!("{}:{}:{}", l.file(), l.line(), l.column()),
        );
        let thread_name = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture();

        tracing::error!(
            target: "soundbot::panic",
            thread = %thread_name,
            location = %location,
            payload = %payload,
            backtrace = %backtrace,
            "unhandled Rust panic"
        );
        flush_stdio();
        default_hook(info);
    }));
}

/// Routes native `whisper.cpp` and `ggml` C/C++ logs through `tracing` once per process.
pub fn install_native_voice_logging() {
    NATIVE_LOG_HOOKS.get_or_init(|| {
        whisper_rs::install_logging_hooks();
    });
}

/// Emits a structured startup diagnostic summary (CPU, extensions, RAM, container limits,
/// build commit, voice engines, installed models) without logging any secrets or credentials.
pub fn log_startup_diagnostics(state: &AppState) {
    let caps = &state.capabilities;
    let cpu_model = caps
        .get::<String>("cpu.model")
        .ok()
        .flatten()
        .unwrap_or_else(|| "unknown".to_owned());
    let cpu_cores = caps
        .get::<u64>("cpu.available_threads")
        .ok()
        .flatten()
        .unwrap_or(0);
    let cpu_extensions = caps
        .get::<Vec<String>>("cpu.instruction_extensions")
        .ok()
        .flatten()
        .unwrap_or_default();
    let memory_total_mb = caps
        .get::<u64>("memory.total_bytes")
        .ok()
        .flatten()
        .map(|b| b / (1024 * 1024));
    let memory_effective_mb = caps
        .get::<u64>("memory.effective_bytes")
        .ok()
        .flatten()
        .map(|b| b / (1024 * 1024));
    let container_memory_limit_mb = caps
        .get::<u64>("memory.container_limit_bytes")
        .ok()
        .flatten()
        .map(|b| b / (1024 * 1024));
    let container_cpu_quota_threads = caps.get::<f64>("cpu.quota_threads").ok().flatten();

    let voice_settings = state.voice.repo().get_settings().unwrap_or_default();
    let providers = state.voice.providers();
    let available_providers: Vec<&str> = providers
        .iter()
        .filter(|p| p.available)
        .map(|p| p.id.as_str())
        .collect();
    let unavailable_providers: Vec<String> = providers
        .iter()
        .filter(|p| !p.available)
        .map(|p| format!("{}:{}", p.id, p.error.as_deref().unwrap_or("unavailable")))
        .collect();

    let voice_models =
        crate::domain::voice::models::list_voice_models(&state.env.storage.data_root);
    let installed_models: Vec<String> = voice_models
        .iter()
        .filter(|m| m.installed)
        .map(|m| format!("{}:{}", m.provider, m.id))
        .collect();

    tracing::info!(
        target: "soundbot::startup",
        app_version = env!("CARGO_PKG_VERSION"),
        build_git_sha = %build_git_sha(),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        cpu_model = %cpu_model,
        cpu_cores,
        cpu_extensions = ?cpu_extensions,
        memory_total_mb = ?memory_total_mb,
        memory_effective_mb = ?memory_effective_mb,
        container_cpu_quota_threads = ?container_cpu_quota_threads,
        container_memory_limit_mb = ?container_memory_limit_mb,
        voice_enabled = voice_settings.enabled,
        voice_stt_provider = %voice_settings.stt_provider,
        voice_stt_model = %voice_settings.stt_model,
        voice_whisper_threads = voice_settings.whisper_threads,
        voice_tts_provider = %voice_settings.tts_provider,
        voice_providers_available = ?available_providers,
        voice_providers_unavailable = ?unavailable_providers,
        voice_models_installed = ?installed_models,
        "startup environment and voice diagnostics"
    );
    flush_stdio();
}

/// Spawns a critical background Tokio task under a lightweight supervisor that logs
/// `JoinError` (panics or unexpected cancellations) as structured `tracing::error!` events.
pub fn spawn_supervised_task<F>(name: &'static str, future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    let handle = tokio::spawn(future);
    tokio::spawn(async move {
        match handle.await {
            Ok(()) => {
                tracing::warn!(
                    target: "soundbot::supervisor",
                    task = name,
                    "background Tokio task exited cleanly"
                );
            }
            Err(err) => {
                tracing::error!(
                    target: "soundbot::supervisor",
                    task = name,
                    is_panic = err.is_panic(),
                    is_cancelled = err.is_cancelled(),
                    error = %err,
                    "critical background Tokio task terminated unexpectedly"
                );
                flush_stdio();
            }
        }
    });
}
