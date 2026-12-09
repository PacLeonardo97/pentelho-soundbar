//! Isolated local application runner. Never reads production environment settings.
use soundbot_server::{
    app::{AppState, build_router},
    config::env::Environment,
    domain::{audio::playback::PlaybackManager, chat_handler::spawn_teamspeak_event_dispatcher},
    infrastructure::{db::Database, hardware::capabilities::HardwareCapabilities},
};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    soundbot_server::infrastructure::tls::initialize_crypto_provider();
    let root = PathBuf::from(std::env::var("SOUNDBOT_LOCAL_DATA")?);
    anyhow::ensure!(root.is_absolute(), "Local data path must be absolute");
    anyhow::ensure!(
        root.join(".streamforge-local-only").is_file(),
        "Refuse data directory without the local-only ownership marker"
    );
    anyhow::ensure!(
        std::env::temp_dir() == root.join("tmp"),
        "TMPDIR must point inside the isolated local data directory"
    );
    let password = std::env::var("SOUNDBOT_LOCAL_PASSWORD")?;
    let secret = std::env::var("SOUNDBOT_LOCAL_JWT")?;
    let mut settings = HashMap::from([
        ("NODE_ENV".to_owned(), "development".to_owned()),
        ("ADMIN_USERNAME".to_owned(), "local".to_owned()),
        ("ADMIN_PASSWORD".to_owned(), password),
        ("JWT_SECRET".to_owned(), secret),
        ("DATA_DIR".to_owned(), root.to_string_lossy().into_owned()),
        ("TS_HOST".to_owned(), "127.0.0.1".to_owned()),
        ("TS_PORT".to_owned(), "19987".to_owned()),
        ("TS_QUERY_HOST".to_owned(), "127.0.0.1".to_owned()),
        ("TS_QUERY_PORT".to_owned(), "19922".to_owned()),
    ]);
    settings.insert("WEB_PORT".into(), "18080".into());
    let env = Environment::from_map(&settings, &root)?;
    let storage = env.storage.clone();
    let db_storage = storage.clone();
    let db = tokio::task::spawn_blocking(move || {
        db_storage.ensure_dirs()?;
        Database::open(&db_storage.database_file)
    })
    .await??;
    let capabilities = HardwareCapabilities::initialize(&db, false, &storage).await?;
    let state = AppState::with_capabilities(env, db, Arc::new(capabilities))?;
    // Passive event dispatch and the queue worker do not initiate a bot connection.
    // Auto-channel, autoconnect and public DHT warm-up are deliberately not started.
    spawn_teamspeak_event_dispatcher(state.clone());
    PlaybackManager::spawn_worker(state.clone());
    let address = std::env::var("SOUNDBOT_LOCAL_BIND").unwrap_or_else(|_| "127.0.0.1:13030".into());
    anyhow::ensure!(
        address == "127.0.0.1:13030" || address == "0.0.0.0:13030",
        "Unexpected local bind address"
    );
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!(
        "Local integration API listening at {address}; startup_ms={}; no automatic TeamSpeak connection",
        started.elapsed().as_millis()
    );
    axum::serve(listener, build_router(state.clone()))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    state.prefetch.clear();
    state.playback.stop();
    state.video_player.stop_broadcast(&state).await;
    state.teamspeak.disconnect().await;
    Ok(())
}
