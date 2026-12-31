use std::net::SocketAddr;

use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::audio::playback::PlaybackManager;
use soundbot_server::domain::auto_channel::AutoChannelManager;
use soundbot_server::domain::chat_handler::spawn_teamspeak_event_dispatcher;
use soundbot_server::infrastructure::db::Database;
use tracing_subscriber::EnvFilter;

fn main() -> anyhow::Result<()> {
    // Isolated persistent Whisper worker mode: runs synchronously over stdin/stdout NDJSON
    // with zero Tokio/Axum/SQLite/TeamSpeak overhead so native FFI crashes never affect the server.
    if std::env::args().any(|arg| arg == "--whisper-worker") {
        return soundbot_server::domain::voice::whisper::run_whisper_worker_stdio();
    }

    if let Some(pos) = std::env::args().position(|arg| arg == "--dump-openapi") {
        use utoipa::OpenApi as _;
        let json = soundbot_server::app::ApiDoc::openapi().to_pretty_json()?;
        if let Some(path) = std::env::args().nth(pos + 1) {
            std::fs::write(&path, format!("{json}\n"))?;
        } else {
            println!("{json}");
        }
        return Ok(());
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run_server())
}

async fn run_server() -> anyhow::Result<()> {
    soundbot_server::infrastructure::tls::initialize_crypto_provider();
    let base_dir = std::env::current_dir()?;
    let env = Environment::from_process(&base_dir)?;
    env.storage.ensure_dirs()?;

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        let directive = format!(
            "{},librqbit_dht=error,webrtc_ice=error,webrtc_mdns=error,webrtc::peer_connection=error,dtls::handshake::handshake_message_client_hello=error",
            env.log_level
        );
        EnvFilter::new(directive)
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();

    soundbot_server::infrastructure::observability::install_global_panic_hook();
    soundbot_server::infrastructure::observability::install_native_voice_logging();

    let db = Database::open(&env.storage.database_file)?;
    let refresh = std::env::args().any(|arg| arg == "--refresh-capabilities");
    let capabilities =
        soundbot_server::infrastructure::hardware::capabilities::HardwareCapabilities::initialize(
            &db,
            refresh,
            &env.storage,
        )
        .await?;
    let port = env.server_port;
    let state = AppState::with_capabilities(env, db, std::sync::Arc::new(capabilities))?;

    soundbot_server::infrastructure::observability::log_startup_diagnostics(&state);

    // Start low-overhead 5s global observability & diagnostics sampler.
    soundbot_server::infrastructure::diagnostics::DiagnosticsService::spawn_sampler(state.clone());

    // Start live TeamSpeak event dispatcher (directory updates, disconnects, chat commands).
    spawn_teamspeak_event_dispatcher(state.clone());

    // Start bounded TeamSpeak PT_VOICE -> StreamForge Opus->PCM -> Voice Triggers listener.
    soundbot_server::domain::voice::service::VoiceTriggerService::spawn_teamspeak_voice_listener(
        state.clone(),
    );

    // Start Audio/Music Playback Worker (automatically consumes queued sounds & music and streams Opus to TS/Browser/Discord).
    PlaybackManager::spawn_worker(state.clone());

    // Start official Discord Gateway + DAVE voice adapter when DISCORD_BOT_TOKEN is configured.
    let discord_env: std::collections::HashMap<String, String> = std::env::vars().collect();
    let discord_cfg = soundbot_server::config::discord::DiscordConfig::from_env(&discord_env);
    state.discord.spawn_gateway(state.clone(), discord_cfg);

    // Start Auto-Channel Manager loop (polls ServerQuery and moves bot to the channel with most users).
    AutoChannelManager::spawn_loop(state.clone());

    // Pre-load validated public DHT bootstrap contacts from SQLite at startup.
    let torrent_warmup = state.torrent.clone();
    tokio::spawn(async move {
        if let Err(err) = torrent_warmup.restore_dht_nodes() {
            tracing::warn!(error = %err, "background BitTorrent DHT contact restoration failed");
        }
    });

    // When Auto-Channel is disabled, connect directly on startup if TS_HOST is configured.
    if !state.settings.auto_channel().enabled {
        spawn_teamspeak_autoconnect(state.clone());
    }

    let router = build_router(state.clone());

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "soundbot-server (Rust) listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    state.host_admin.teamspeak_panel.shutdown();
    state.torrent.shutdown().await;
    state.discord.shutdown().await;
    let _ = state.teamspeak.disconnect().await;
    tracing::info!("soundbot-server (Rust) shut down cleanly");
    Ok(())
}

fn spawn_teamspeak_autoconnect(state: AppState) {
    tokio::spawn(async move {
        let mut backoff_secs = 5u64;
        loop {
            let conn = state.settings.connection();
            let host = conn
                .host
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| state.env.ts_host.clone());
            if host.trim().is_empty() {
                return;
            }
            let port = conn.port.unwrap_or(state.env.ts_port);
            let app_cfg = state.settings.application();

            let connect_res = match state
                .teamspeak
                .connect(
                    &state.env,
                    &host,
                    port,
                    &app_cfg.bot_name,
                    app_cfg.channel.trim(),
                )
                .await
            {
                Ok(status) => Ok(status),
                Err(err) if !app_cfg.channel.trim().is_empty() => {
                    tracing::warn!(
                        configured_channel = %app_cfg.channel,
                        error = %err,
                        "TeamSpeak auto-connect failed with configured default channel; retrying with server default channel"
                    );
                    state
                        .teamspeak
                        .connect(&state.env, &host, port, &app_cfg.bot_name, "")
                        .await
                }
                Err(err) => Err(err),
            };

            match connect_res {
                Ok(status) => {
                    tracing::info!(?status, "TeamSpeak auto-connect succeeded");
                    let _ = state.media_video.reattach_adapter("teamspeak");
                    if let Ok(val) = serde_json::to_value(&status) {
                        state.broadcast("bot.connected", val);
                    }
                    return;
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        retry_in_secs = backoff_secs,
                        "TeamSpeak auto-connect failed, retrying"
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(60);
                }
            }
        }
    });
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {
            tracing::info!(target: "soundbot::lifecycle", signal = "SIGINT", "shutdown signal received");
        }
        () = terminate => {
            tracing::info!(target: "soundbot::lifecycle", signal = "SIGTERM", "shutdown signal received");
        }
    }
    soundbot_server::infrastructure::observability::flush_stdio();
}
