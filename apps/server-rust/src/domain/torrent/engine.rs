use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use streamforge_rs::CancellationToken;
use streamforge_rs::torrent::http::{Bridge, BridgeEndpoint, Config as BridgeConfig, TorrentFile};
use streamforge_rs::torrent::policy::NetworkPolicy;
use streamforge_rs::torrent::{
    Config as StreamforgeTorrentConfig, Engine as StreamforgeEngine, EngineResources, OpenOptions,
    ProgressiveConfig, SwarmState, Torrent as StreamforgeTorrent,
};
use tokio::sync::Mutex;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::config::constants::{
    DHT_MAX_NODE_AGE_DAYS, DHT_MAX_NODE_FAILURES, DHT_MAX_PERSISTED_NODES,
    TORRENT_INACTIVITY_WATCHDOG_MS,
};
use crate::domain::torrent::magnet::parse_magnet;
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::dht::{DhtNodeRepository, DhtNodeRow};
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};
use crate::shared::security::is_public_ip;

pub const DHT_BOOTSTRAP_NODES: &[(&str, u16)] = &[
    ("router.bittorrent.com", 6881),
    ("router.utorrent.com", 6881),
    ("dht.transmissionbt.com", 6881),
    ("dht.aelitis.com", 6881),
];

/// Maximum number of persisted SQLite DHT nodes included in bootstrap contact admission.
const DHT_MAX_BOOTSTRAP_SQLITE_NODES: usize = 4;

/// Bounded logical RAM budget for progressive piece caching (64 MiB — safe on `RPi` 5).
const PROGRESSIVE_MEMORY_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum single piece size supported by the progressive engine (16 MiB).
const PROGRESSIVE_MAX_PIECE_BYTES: u32 = 16 * 1024 * 1024;
/// Progressive read-ahead window (4 MiB).
const PROGRESSIVE_READ_AHEAD_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum concurrent in-flight pieces per progressive reader.
const PROGRESSIVE_MAX_INFLIGHT_PIECES: usize = 4;
/// Maximum simultaneous torrent sessions admitted by the progressive engine.
const PROGRESSIVE_MAX_SESSIONS: usize = 4;

const VIDEO_EXTENSIONS: &[&str] = &[
    ".mp4", ".mkv", ".webm", ".avi", ".mov", ".m4v", ".ts", ".m2ts", ".flv", ".wmv",
];

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFileEntry {
    pub index: usize,
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TorrentResolutionResponse {
    pub resolution_id: String,
    pub info_hash: String,
    pub title: String,
    pub metadata_status: String,
    pub declared_size_bytes: Option<u64>,
    pub files: PaginatedResponse<TorrentFileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TorrentSourceRecord {
    pub id: String,
    pub info_hash: String,
    pub file_index: i64,
    pub magnet: String,
    pub file_path: String,
    pub file_size: i64,
    pub title: String,
    pub description: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DhtMetrics {
    pub known_nodes: usize,
    pub restored_nodes: usize,
    pub discovered_nodes: usize,
    pub discarded_nodes: usize,
    pub available_nodes: usize,
    pub configured_routers: usize,
    pub responsive_nodes: usize,
    pub questionable_nodes: usize,
    pub bad_nodes: usize,
    pub routing_table_v4: usize,
    pub routing_table_v6: usize,
    pub outstanding_requests: usize,
}

#[derive(Debug, Clone)]
struct StoredResolution {
    magnet: String,
    info_hash: String,
    title: String,
    files: Vec<TorrentFileEntry>,
}

/// Live `BitTorrent` swarm/buffer telemetry matching `@soundbot/shared`'s `TorrentMetrics`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TorrentPlaybackMetrics {
    pub peers: u32,
    pub download_bytes_per_second: u64,
    pub received_bytes: u64,
    pub buffer_bytes: u64,
    pub buffer_seconds: Option<f64>,
    pub temporary_bytes: u64,
    pub cache_bytes: u64,
    pub swarm: String,
}

/// Active localhost HTTP Range stream backed by Streamforge's progressive `Torrent` + `Bridge`.
pub struct TorrentHttpStream {
    pub url: String,
    pub file_name: String,
    pub file_size: u64,
    pub info_hash: String,
    pub chosen_idx: usize,
    pub stop_flag: Arc<AtomicBool>,
    endpoint: BridgeEndpoint,
    last_read_pos: AtomicU64,
    torrent: Arc<StreamforgeTorrent>,
    bridge: Arc<Mutex<Option<Bridge>>>,
    cleanup: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Drop for TorrentHttpStream {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

impl TorrentHttpStream {
    /// Typed, unforgeable Streamforge bridge endpoint for `MixedAvInput::Bridge`.
    #[must_use]
    pub fn bridge_endpoint(&self) -> BridgeEndpoint {
        self.endpoint.clone()
    }

    /// Current playback byte position observed by the HTTP Range bridge.
    #[must_use]
    pub fn read_position(&self) -> u64 {
        if let Ok(guard) = self.bridge.try_lock()
            && let Some(bridge) = guard.as_ref()
        {
            let pos = bridge.read_position();
            self.last_read_pos.store(pos, Ordering::Relaxed);
            return pos;
        }
        self.last_read_pos.load(Ordering::Relaxed)
    }

    /// Stop the bridge and join request cleanup before releasing playback ownership.
    pub async fn shutdown(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(task) = self.cleanup.lock().await.take()
            && let Err(error) = task.await
        {
            tracing::error!(%error, "Range cleanup task failed");
        }
    }

    /// Probe only this library-created loopback endpoint, without downloading a movie.
    pub async fn probe(&self) -> AppResult<crate::infrastructure::video_probe::VideoProbeInfo> {
        let bridge = self.bridge.lock().await;
        let bridge = bridge
            .as_ref()
            .ok_or_else(|| AppError::conflict("Torrent stream stopped"))?;
        let metadata = crate::infrastructure::streamforge_media::video()?
            .probe_bridge(bridge, &CancellationToken::new())
            .await
            .map_err(crate::infrastructure::streamforge_media::media_error)?;
        crate::infrastructure::video_probe::video_info(metadata)
    }

    /// Reads live swarm/buffer telemetry from Streamforge's progressive `Torrent`,
    /// separating received bytes, retained cache bytes, and contiguous playable bytes
    /// starting at the active bridge read position.
    pub fn metrics(&self) -> TorrentPlaybackMetrics {
        let telemetry = self.torrent.telemetry(self.chosen_idx);
        let position = self.read_position().min(self.file_size);
        let playable = self
            .torrent
            .playable_bytes(self.chosen_idx, position)
            .unwrap_or(0);
        let received_bytes = telemetry.fetched_bytes.max(self.torrent.downloaded_bytes());
        let temporary_bytes = telemetry
            .fetched_bytes
            .saturating_sub(telemetry.checked_bytes);
        let cache_bytes = telemetry.retained_bytes;
        let buffer_bytes = playable;
        let swarm = match telemetry.state {
            Some(SwarmState::Initializing) => "resolving_metadata",
            Some(SwarmState::Error) => "temporarily_unavailable",
            Some(SwarmState::Paused) | None => "connecting",
            Some(SwarmState::Live) => {
                if telemetry.live_peers == 0 {
                    "searching_peers"
                } else if received_bytes == 0 {
                    "connecting"
                } else {
                    "connected"
                }
            }
        }
        .to_owned();

        TorrentPlaybackMetrics {
            peers: telemetry.live_peers,
            download_bytes_per_second: telemetry.download_bytes_per_second,
            received_bytes,
            buffer_bytes,
            buffer_seconds: None,
            temporary_bytes,
            cache_bytes,
            swarm,
        }
    }
}

#[derive(Clone)]
pub struct TorrentEngine {
    db: Database,
    dht_repo: DhtNodeRepository,
    resolutions: Arc<RwLock<HashMap<String, StoredResolution>>>,
    metrics: Arc<RwLock<DhtMetrics>>,
    policy: Arc<NetworkPolicy>,
    public_discovery: bool,
    shared_engine: Arc<std::sync::Mutex<Option<Arc<StreamforgeEngine>>>>,
    managed: Arc<Mutex<HashMap<String, Arc<StreamforgeTorrent>>>>,
}

impl TorrentEngine {
    pub fn new(db: Database) -> Self {
        Self {
            dht_repo: DhtNodeRepository::new(db.clone()),
            db,
            resolutions: Arc::new(RwLock::new(HashMap::new())),
            metrics: Arc::new(RwLock::new(DhtMetrics::default())),
            policy: Arc::new(NetworkPolicy::public_internet()),
            public_discovery: true,
            shared_engine: Arc::new(std::sync::Mutex::new(None)),
            managed: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Configures an explicit finite destination policy (used by deterministic local tests).
    /// Production defaults to `NetworkPolicy::public_internet()` and public discovery enabled.
    #[must_use]
    pub fn with_destination_policy(
        mut self,
        policy: Arc<NetworkPolicy>,
        public_discovery: bool,
    ) -> Self {
        self.policy = policy;
        self.public_discovery = public_discovery;
        self.shared_engine = Arc::new(std::sync::Mutex::new(None));
        self
    }

    /// Snapshot of global logical resource usage from the shared progressive engine, if initialized.
    #[must_use]
    pub fn engine_resources(&self) -> Option<EngineResources> {
        self.shared_engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|engine| engine.resources())
    }

    /// Returns the single shared Streamforge progressive engine so memory, session, and
    /// reader budgets are strictly enforced globally across all torrent operations.
    fn shared_progressive_engine(&self) -> AppResult<Arc<StreamforgeEngine>> {
        let mut guard = self
            .shared_engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(engine) = guard.as_ref() {
            return Ok(Arc::clone(engine));
        }

        let engine = self.build_progressive_engine(Duration::from_secs(45))?;
        let engine = Arc::new(engine);
        *guard = Some(Arc::clone(&engine));
        Ok(engine)
    }

    /// Builds a bounded Streamforge progressive engine honoring the active destination policy,
    /// per-stage timeouts, and SQLite DHT bootstrap contacts when public discovery is enabled.
    fn build_progressive_engine(&self, timeout: Duration) -> AppResult<StreamforgeEngine> {
        let mut engine = StreamforgeEngine::new_progressive(
            StreamforgeTorrentConfig {
                memory_bytes: PROGRESSIVE_MEMORY_BYTES,
                piece_bytes: PROGRESSIVE_MAX_PIECE_BYTES,
                sessions: PROGRESSIVE_MAX_SESSIONS,
                timeout,
                bootstrap_timeout: Some(Duration::from_secs(20)),
                metadata_timeout: Some(timeout),
                read_timeout: Some(Duration::from_secs(45)),
                public_discovery: self.public_discovery,
                ..StreamforgeTorrentConfig::default()
            },
            ProgressiveConfig {
                read_ahead_bytes: PROGRESSIVE_READ_AHEAD_BYTES,
                max_inflight_pieces: NonZeroUsize::new(PROGRESSIVE_MAX_INFLIGHT_PIECES)
                    .expect("PROGRESSIVE_MAX_INFLIGHT_PIECES is non-zero"),
            },
        )
        .map_err(crate::infrastructure::streamforge_media::media_error)?
        .with_destination_policy(Arc::clone(&self.policy))
        .map_err(crate::infrastructure::streamforge_media::media_error)?;

        if self.public_discovery {
            let contacts = self.build_dht_contacts()?;
            engine = engine
                .with_dht_contacts(contacts)
                .map_err(crate::infrastructure::streamforge_media::media_error)?;
        }

        Ok(engine)
    }

    /// Removes and shuts down an idle managed torrent by `info_hash` when no active
    /// `TorrentHttpStream` holds a reference. Returns `true` if removed.
    pub async fn remove_managed(&self, info_hash: &str) -> bool {
        let removed = {
            let mut guard = self.managed.lock().await;
            if guard
                .get(info_hash)
                .is_some_and(|t| Arc::strong_count(t) == 1)
            {
                guard.remove(info_hash)
            } else {
                None
            }
        };
        if let Some(torrent) = removed {
            if let Ok(owned) = Arc::try_unwrap(torrent) {
                owned.shutdown().await;
            }
            return true;
        }
        false
    }

    /// Evicts one idle cached torrent when `managed` reaches `PROGRESSIVE_MAX_SESSIONS`
    /// so new torrent resolutions/streams are never blocked by stale cached entries.
    async fn evict_idle_managed_if_full(&self) {
        let victim = {
            let mut guard = self.managed.lock().await;
            if guard.len() < PROGRESSIVE_MAX_SESSIONS {
                return;
            }
            let key = guard
                .iter()
                .find(|(_, torrent)| Arc::strong_count(torrent) == 1)
                .map(|(k, _)| k.clone());
            key.and_then(|k| guard.remove(&k))
        };
        if let Some(torrent) = victim
            && let Ok(owned) = Arc::try_unwrap(torrent)
        {
            owned.shutdown().await;
        }
    }

    /// Gracefully shuts down all managed torrents and the shared Streamforge engine,
    /// persisting final responsive DHT contacts to SQLite.
    pub async fn shutdown(&self) {
        let drained: Vec<Arc<StreamforgeTorrent>> = {
            let mut guard = self.managed.lock().await;
            guard.drain().map(|(_, t)| t).collect()
        };
        for torrent in drained {
            if let Ok(owned) = Arc::try_unwrap(torrent) {
                owned.shutdown().await;
            }
        }
        let engine = {
            self.shared_engine
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        };
        if let Some(engine) = engine {
            let cancel = CancellationToken::new();
            if let Err(err) = engine.shutdown(&cancel).await {
                tracing::warn!(error = %err, "failed to persist DHT contacts during torrent engine shutdown");
            }
            if let Some(cleanup_err) = engine.last_cleanup_error() {
                tracing::warn!(error = %cleanup_err, "torrent engine reported cleanup error during shutdown");
            }
        }
    }

    /// Opportunistic offline magnet registration (used in fast unit tests & offline fallback).
    pub fn resolve_opportunistic(
        &self,
        raw_magnet: &str,
        pagination: Pagination,
    ) -> AppResult<TorrentResolutionResponse> {
        let parsed = parse_magnet(raw_magnet)?;
        let resolution_id = Uuid::new_v4().to_string();
        let title = parsed
            .display_name
            .clone()
            .unwrap_or_else(|| parsed.info_hash.clone());

        let stored = StoredResolution {
            magnet: raw_magnet.trim().to_owned(),
            info_hash: parsed.info_hash.clone(),
            title: title.clone(),
            files: Vec::new(),
        };
        self.resolutions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(resolution_id.clone(), stored);

        Ok(TorrentResolutionResponse {
            resolution_id,
            info_hash: parsed.info_hash,
            title,
            metadata_status: "declared".to_owned(),
            declared_size_bytes: parsed.exact_length,
            files: pagination.response(Vec::new(), 0),
        })
    }

    fn build_resolution_from_torrent(
        &self,
        raw_magnet: &str,
        info_hash: &str,
        fallback_title: &str,
        exact_length: Option<u64>,
        torrent: &StreamforgeTorrent,
        pagination: Pagination,
    ) -> TorrentResolutionResponse {
        let resolution_id = Uuid::new_v4().to_string();
        let all_files: Vec<TorrentFileEntry> = torrent
            .files()
            .iter()
            .map(|fi| {
                let path = fi.path.to_string_lossy().into_owned();
                let name = fi
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&path)
                    .to_owned();
                TorrentFileEntry {
                    index: fi.index,
                    name,
                    path,
                    size_bytes: fi.length,
                }
            })
            .collect();

        let video_files: Vec<TorrentFileEntry> = all_files
            .iter()
            .filter(|f| is_video_filename(&f.name))
            .cloned()
            .collect();
        let selected_files = if video_files.is_empty() {
            all_files
        } else {
            video_files
        };
        let total_size: u64 = selected_files.iter().map(|f| f.size_bytes).sum();
        let resolved_title = torrent
            .name()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| fallback_title.to_owned(), ToOwned::to_owned);

        let total = selected_files.len() as u64;
        let start = usize::try_from(pagination.offset).unwrap_or(usize::MAX);
        let limit = usize::try_from(pagination.limit).unwrap_or(20);
        let page_files = selected_files
            .iter()
            .skip(start)
            .take(limit)
            .cloned()
            .collect();

        self.resolutions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                resolution_id.clone(),
                StoredResolution {
                    magnet: raw_magnet.trim().to_owned(),
                    info_hash: info_hash.to_owned(),
                    title: resolved_title.clone(),
                    files: selected_files,
                },
            );

        TorrentResolutionResponse {
            resolution_id,
            info_hash: info_hash.to_owned(),
            title: resolved_title,
            metadata_status: "resolved".to_owned(),
            declared_size_bytes: Some(total_size).filter(|&s| s > 0).or(exact_length),
            files: pagination.response(page_files, total),
        }
    }

    /// Live opportunistic magnet resolution via Streamforge's progressive engine.
    /// Attempts to fetch real metadata and file list within `timeout`; if no peers respond in time,
    /// falls back cleanly to `"declared"` metadata so registration is never blocked.
    pub async fn resolve_magnet_live(
        &self,
        raw_magnet: &str,
        pagination: Pagination,
        timeout: Duration,
    ) -> AppResult<TorrentResolutionResponse> {
        self.resolve_magnet_live_with_peers(raw_magnet, Vec::new(), pagination, timeout)
            .await
    }

    /// Live magnet resolution with explicit initial peers (subject to `NetworkPolicy`).
    pub async fn resolve_magnet_live_with_peers(
        &self,
        raw_magnet: &str,
        initial_peers: Vec<SocketAddr>,
        pagination: Pagination,
        timeout: Duration,
    ) -> AppResult<TorrentResolutionResponse> {
        let parsed = parse_magnet(raw_magnet)?;
        let fallback_title = parsed
            .display_name
            .clone()
            .unwrap_or_else(|| parsed.info_hash.clone());

        // Fast path: reuse an already-managed progressive torrent handle.
        let existing = {
            let guard = self.managed.lock().await;
            guard.get(&parsed.info_hash).cloned()
        };
        if let Some(torrent) = existing {
            return Ok(self.build_resolution_from_torrent(
                raw_magnet,
                &parsed.info_hash,
                &fallback_title,
                parsed.exact_length,
                &torrent,
                pagination,
            ));
        }

        let engine = match self.shared_progressive_engine() {
            Ok(e) => e,
            Err(err) => {
                tracing::warn!(error = %err, "Streamforge torrent engine unavailable; falling back to declared metadata");
                return self.resolve_opportunistic(raw_magnet, pagination);
            }
        };

        self.evict_idle_managed_if_full().await;
        let cancel = CancellationToken::new();
        let canonical = parsed.canonical_uri();
        let open_opts = OpenOptions::new()
            .with_initial_peers(initial_peers)
            .with_metadata_timeout(timeout);
        // Allow Streamforge to complete its internal bounded DHT recovery and
        // cleanup without premature outer Future cancellation.
        let outer_deadline = timeout.saturating_add(Duration::from_secs(20));
        let outcome = tokio::time::timeout(
            outer_deadline,
            engine.open_magnet_with_options(&canonical, open_opts, &cancel),
        )
        .await;
        self.sync_dht_metrics(engine.dht_metrics().await);
        if let Some(dht_err) = engine.last_dht_error() {
            tracing::warn!(info_hash = %parsed.info_hash, error = %dht_err, "Streamforge recorded non-fatal DHT error");
        }
        match outcome {
            Ok(Ok(torrent)) => {
                if self.public_discovery
                    && let Err(err) = torrent.checkpoint_dht(&cancel).await
                {
                    tracing::warn!(error = %err, "failed to checkpoint responsive DHT contacts after magnet resolution");
                }
                let discovery = torrent.discovery_metrics();
                let torrent = Arc::new(torrent);
                let response = self.build_resolution_from_torrent(
                    raw_magnet,
                    &parsed.info_hash,
                    &fallback_title,
                    parsed.exact_length,
                    &torrent,
                    pagination,
                );
                self.managed
                    .lock()
                    .await
                    .insert(parsed.info_hash.clone(), torrent);
                tracing::info!(
                    info_hash = %parsed.info_hash,
                    files = response.files.meta.total,
                    peers_live = discovery.peers_live,
                    dht_responsive = discovery.dht.responsive_nodes,
                    bootstrap_ms = discovery.bootstrap_ms,
                    metadata_ms = discovery.metadata_ms,
                    "resolved live torrent metadata via Streamforge progressive engine"
                );
                Ok(response)
            }
            Ok(Err(err)) => {
                let recovery_attempts = engine.recovery_attempts().await;
                tracing::warn!(
                    info_hash = %parsed.info_hash,
                    reason = %describe_torrent_error(&err),
                    recovery_attempts,
                    "live torrent metadata lookup failed; using declared metadata"
                );
                self.resolve_opportunistic(raw_magnet, pagination)
            }
            Err(_) => {
                cancel.cancel();
                tracing::info!(
                    info_hash = %parsed.info_hash,
                    "live torrent metadata hit outer safety deadline; registering with declared metadata"
                );
                self.resolve_opportunistic(raw_magnet, pagination)
            }
        }
    }

    pub fn list_resolution_files(
        &self,
        resolution_id: &str,
        pagination: Pagination,
    ) -> AppResult<PaginatedResponse<TorrentFileEntry>> {
        let guard = self
            .resolutions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let res = guard
            .get(resolution_id)
            .ok_or_else(|| AppError::not_found("Resolução de torrent não encontrada"))?;
        let total = res.files.len() as u64;
        let start = usize::try_from(pagination.offset).unwrap_or(usize::MAX);
        let limit = usize::try_from(pagination.limit).unwrap_or(20);
        let slice = if start >= res.files.len() {
            Vec::new()
        } else {
            res.files[start..(start + limit).min(res.files.len())].to_vec()
        };
        Ok(pagination.response(slice, total))
    }

    /// Registers a resolved (or declared) torrent into SQLite `torrent_sources` for playback/queueing.
    pub fn register_source(
        &self,
        resolution_id: &str,
        file_index: Option<i64>,
        title_override: Option<&str>,
        description: Option<&str>,
    ) -> AppResult<TorrentSourceRecord> {
        let stored = {
            let guard = self
                .resolutions
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(resolution_id).cloned().ok_or_else(|| {
                AppError::not_found("Resolução de torrent expirada ou inexistente")
            })?
        };

        let chosen_file = if let Some(idx) = file_index.filter(|&i| i >= 0) {
            usize::try_from(idx)
                .ok()
                .and_then(|u| stored.files.iter().find(|f| f.index == u))
                .cloned()
        } else {
            stored.files.iter().max_by_key(|f| f.size_bytes).cloned()
        };

        let (chosen_idx, file_path, file_size, default_title) = match chosen_file {
            Some(f) => (
                i64::try_from(f.index).unwrap_or(0),
                f.path,
                i64::try_from(f.size_bytes).unwrap_or(0),
                f.name,
            ),
            None => (-1, String::new(), 0, stored.title.clone()),
        };

        let id = Uuid::now_v7().to_string();
        let title = title_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&default_title)
            .to_owned();
        let desc = description.unwrap_or("").to_owned();

        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO torrent_sources(id, info_hash, file_index, magnet, file_path, size_bytes, title, description) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    stored.info_hash,
                    chosen_idx,
                    stored.magnet,
                    file_path,
                    file_size,
                    title,
                    desc
                ],
            )?;
            Ok(())
        })?;

        self.get_source(&id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar fonte de torrent criada"))
    }

    pub fn get_source(&self, id: &str) -> AppResult<Option<TorrentSourceRecord>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, info_hash, file_index, magnet, file_path, size_bytes, title, description, created_at \
                 FROM torrent_sources WHERE id = ?1",
                params![id],
                |row| {
                    Ok(TorrentSourceRecord {
                        id: row.get(0)?,
                        info_hash: row.get(1)?,
                        file_index: row.get(2)?,
                        magnet: row.get(3)?,
                        file_path: row.get(4)?,
                        file_size: row.get(5)?,
                        title: row.get(6)?,
                        description: row.get(7)?,
                        created_at: row.get(8)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Opens a live progressive `BitTorrent` stream via Streamforge and exposes it on a
    /// localhost HTTP Range endpoint ready for `ffmpeg`.
    pub async fn open_http_stream(
        &self,
        raw_magnet: &str,
        preferred_file_index: Option<usize>,
    ) -> AppResult<TorrentHttpStream> {
        self.open_http_stream_with_peers(raw_magnet, preferred_file_index, Vec::new())
            .await
    }

    /// Opens a live progressive `BitTorrent` stream with explicit initial peers (enforcing `NetworkPolicy`).
    pub async fn open_http_stream_with_peers(
        &self,
        raw_magnet: &str,
        preferred_file_index: Option<usize>,
        initial_peers: Vec<SocketAddr>,
    ) -> AppResult<TorrentHttpStream> {
        let parsed = parse_magnet(raw_magnet)?;

        let existing = {
            let guard = self.managed.lock().await;
            guard.get(&parsed.info_hash).cloned()
        };

        let torrent: Arc<StreamforgeTorrent> = if let Some(t) = existing {
            t
        } else {
            self.evict_idle_managed_if_full().await;
            let engine = self.shared_progressive_engine()?;
            let cancel = CancellationToken::new();
            let canonical = parsed.canonical_uri();
            let metadata_deadline = Duration::from_secs(45);
            let open_opts = OpenOptions::new()
                .with_initial_peers(initial_peers)
                .with_metadata_timeout(metadata_deadline);
            let opened_result = tokio::time::timeout(
                metadata_deadline.saturating_add(Duration::from_secs(20)),
                engine.open_magnet_with_options(&canonical, open_opts, &cancel),
            )
            .await;
            self.sync_dht_metrics(engine.dht_metrics().await);
            let opened = opened_result
                .map_err(|_| {
                    cancel.cancel();
                    AppError::service_unavailable(
                        "Tempo limite excedido aguardando peers/metadados do torrent (verifique se há seeds ativos ou conectividade DHT/tracker)",
                    )
                })?
                .map_err(|err| AppError::service_unavailable(describe_torrent_error(&err)))?;
            if self.public_discovery
                && let Err(err) = opened.checkpoint_dht(&cancel).await
            {
                tracing::warn!(error = %err, "failed to checkpoint responsive DHT contacts after opening stream");
            }
            let opened = Arc::new(opened);
            self.managed
                .lock()
                .await
                .insert(parsed.info_hash.clone(), Arc::clone(&opened));
            opened
        };

        let (chosen_idx, file_name, file_size) =
            select_torrent_file(&torrent, preferred_file_index);
        let source = TorrentFile::new(Arc::clone(&torrent), chosen_idx)
            .map_err(crate::infrastructure::streamforge_media::media_error)?;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let bridge = Bridge::start(
            Arc::new(source),
            BridgeConfig {
                connections: 8,
                timeout: Duration::from_secs(120),
                ..BridgeConfig::default()
            },
        )
        .await
        .map_err(crate::infrastructure::streamforge_media::media_error)?;
        let url = bridge.url().to_owned();
        let endpoint = bridge.endpoint();
        let bridge = Arc::new(Mutex::new(Some(bridge)));
        let cleanup_bridge = Arc::clone(&bridge);
        let stopped = Arc::clone(&stop_flag);
        let cleanup = tokio::spawn(async move {
            while !stopped.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if let Some(bridge) = cleanup_bridge.lock().await.take()
                && let Err(error) = bridge.shutdown().await
            {
                tracing::error!(%error, "Torrent Range bridge shutdown failed");
            }
        });

        Ok(TorrentHttpStream {
            url,
            file_name,
            file_size,
            info_hash: parsed.info_hash,
            chosen_idx,
            stop_flag,
            endpoint,
            last_read_pos: AtomicU64::new(0),
            torrent,
            bridge,
            cleanup: Mutex::new(Some(cleanup)),
        })
    }

    /// Computes non-fatal inactivity watchdog recovery backoff (15s base, capped at 120s).
    pub const fn watchdog_backoff_ms(attempt: u32) -> u64 {
        let shift = if attempt > 3 { 3 } else { attempt };
        let ms = TORRENT_INACTIVITY_WATCHDOG_MS << shift;
        if ms > 120_000 { 120_000 } else { ms }
    }
}

fn describe_torrent_error(err: &streamforge_rs::Error) -> String {
    match err {
        streamforge_rs::Error::Timeout => {
            "Tempo limite excedido na descoberta de peers ou metadados do torrent".to_owned()
        }
        streamforge_rs::Error::Cancelled => "Operação de torrent cancelada".to_owned(),
        streamforge_rs::Error::Invalid(reason) if reason.contains("policy") => {
            "Destino bloqueado pela política de rede de torrent".to_owned()
        }
        streamforge_rs::Error::Invalid(reason) if reason.contains("private") => {
            "Torrent privado não é permitido em modo de descoberta pública".to_owned()
        }
        streamforge_rs::Error::Exhausted(_) => {
            "Limite de sessões, peers ou memória de torrent atingido".to_owned()
        }
        _ => "Falha ao conectar aos peers do torrent".to_owned(),
    }
}

fn select_torrent_file(
    torrent: &StreamforgeTorrent,
    preferred_file_index: Option<usize>,
) -> (usize, String, u64) {
    let files = torrent.files();
    if let Some(idx) = preferred_file_index
        && let Some(fi) = files.get(idx)
    {
        let name = fi
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("video")
            .to_owned();
        return (fi.index, name, fi.length);
    }

    let mut best_video: Option<(usize, String, u64)> = None;
    let mut best_any: Option<(usize, String, u64)> = None;
    for fi in files {
        let name = fi
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("video")
            .to_owned();
        if is_video_filename(&name) && best_video.as_ref().is_none_or(|b| fi.length > b.2) {
            best_video = Some((fi.index, name.clone(), fi.length));
        }
        if best_any.as_ref().is_none_or(|b| fi.length > b.2) {
            best_any = Some((fi.index, name, fi.length));
        }
    }
    best_video
        .or(best_any)
        .unwrap_or((0, "video".to_owned(), 0))
}

pub fn is_video_filename(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIDEO_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

pub fn is_valid_dht_node(host: &str, port: u16) -> bool {
    if port == 0 {
        return false;
    }
    host.parse::<IpAddr>().is_ok_and(is_public_ip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_only_public_dht_nodes_and_allows_opportunistic_registration() {
        let db = Database::open_in_memory().expect("db");
        let engine = TorrentEngine::new(db);

        // Private/loopback IPs must be rejected.
        assert!(
            !engine
                .record_dht_node("127.0.0.1", 6881, "dht")
                .expect("private")
        );
        assert!(
            !engine
                .record_dht_node("192.168.1.5", 6881, "dht")
                .expect("lan")
        );
        // Public IP must be persisted and restored.
        assert!(
            engine
                .record_dht_node("8.8.8.8", 6881, "dht")
                .expect("public")
        );

        let restored = engine.restore_dht_nodes().expect("restore");
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].host, "8.8.8.8");

        let bootstrap = engine.build_bootstrap_addrs();
        assert!(bootstrap.contains(&"8.8.8.8:6881".to_owned()));
        assert!(bootstrap.contains(&"router.bittorrent.com:6881".to_owned()));
        assert!(bootstrap.contains(&"dht.transmissionbt.com:6881".to_owned()));

        // Opportunistic registration succeeds without peers or trackers.
        let res = engine
            .resolve_opportunistic(
                "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Demo+Video",
                Pagination {
                    page: 1,
                    limit: 20,
                    offset: 0,
                },
            )
            .expect("opportunistic");
        assert_eq!(res.metadata_status, "declared");
        assert_eq!(res.title, "Demo Video");
        assert_eq!(TorrentEngine::watchdog_backoff_ms(0), 15_000);
        assert_eq!(TorrentEngine::watchdog_backoff_ms(3), 120_000);
    }
}

#[cfg(test)]
#[path = "streamforge_tests.rs"]
mod streamforge_tests;

mod dht;
