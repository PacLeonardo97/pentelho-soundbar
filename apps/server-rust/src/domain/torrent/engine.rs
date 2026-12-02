use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ManagedTorrent, Session,
    SessionOptions,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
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

/// Maximum number of persisted SQLite DHT nodes included in `librqbit`'s permanent
/// bootstrap retry list. `librqbit_dht` spawns an infinite retry loop for every
/// bootstrap address, so passing hundreds of transient peer IPs floods logs and
/// UDP sockets with bootstrap warnings.
const DHT_MAX_BOOTSTRAP_SQLITE_NODES: usize = 4;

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

/// Active localhost HTTP Range stream backed by a live `librqbit::FileStream`.
pub struct TorrentHttpStream {
    pub url: String,
    pub file_name: String,
    pub file_size: u64,
    pub info_hash: String,
    pub chosen_idx: usize,
    pub stop_flag: Arc<AtomicBool>,
    handle: Arc<ManagedTorrent>,
}

impl TorrentHttpStream {
    /// Reads live swarm/buffer telemetry from the underlying `librqbit::ManagedTorrent`.
    pub fn metrics(&self) -> TorrentPlaybackMetrics {
        let stats = self.handle.stats();
        let file_downloaded = stats
            .file_progress
            .get(self.chosen_idx)
            .copied()
            .unwrap_or(stats.progress_bytes);
        let (peers, download_bps, fetched_bytes, checked_bytes) = match stats.live.as_ref() {
            Some(live) => (
                live.snapshot.peer_stats.live,
                live.download_speed.as_bytes(),
                live.snapshot.fetched_bytes,
                live.snapshot.downloaded_and_checked_bytes,
            ),
            None => (0, 0, stats.progress_bytes, stats.progress_bytes),
        };
        let received_bytes = file_downloaded.max(fetched_bytes);
        let temporary_bytes = fetched_bytes.saturating_sub(checked_bytes);
        let cache_bytes = file_downloaded;
        let buffer_bytes = file_downloaded;
        let swarm = match stats.state {
            librqbit::TorrentStatsState::Initializing { .. } => "resolving_metadata",
            librqbit::TorrentStatsState::Error => "temporarily_unavailable",
            librqbit::TorrentStatsState::Paused => "connecting",
            librqbit::TorrentStatsState::Live => {
                if peers == 0 {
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
            peers,
            download_bytes_per_second: download_bps,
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
    session: Arc<Mutex<Option<Arc<Session>>>>,
    managed: Arc<Mutex<HashMap<String, Arc<ManagedTorrent>>>>,
    active_files: Arc<Mutex<HashMap<String, HashSet<usize>>>>,
    download_dir: PathBuf,
}

impl TorrentEngine {
    pub fn new(db: Database) -> Self {
        let download_dir = std::env::temp_dir().join("soundbot-torrents");
        Self {
            dht_repo: DhtNodeRepository::new(db.clone()),
            db,
            resolutions: Arc::new(RwLock::new(HashMap::new())),
            metrics: Arc::new(RwLock::new(DhtMetrics::default())),
            session: Arc::new(Mutex::new(None)),
            managed: Arc::new(Mutex::new(HashMap::new())),
            active_files: Arc::new(Mutex::new(HashMap::new())),
            download_dir,
        }
    }

    /// Restores valid public DHT nodes from SQLite (`dht_nodes`), pruning expired/failing nodes.
    pub fn restore_dht_nodes(&self) -> AppResult<Vec<DhtNodeRow>> {
        let discarded = self
            .dht_repo
            .prune(DHT_MAX_NODE_AGE_DAYS, DHT_MAX_NODE_FAILURES)?;
        let rows = self.dht_repo.list_recent(
            DHT_MAX_NODE_AGE_DAYS,
            DHT_MAX_NODE_FAILURES,
            DHT_MAX_PERSISTED_NODES,
        )?;

        let mut valid = Vec::with_capacity(rows.len());
        let mut rejected = discarded;
        for row in rows {
            if is_valid_dht_node(&row.host, row.port) {
                valid.push(row);
            } else {
                rejected += 1;
            }
        }

        let mut metrics = self
            .metrics
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        metrics.restored_nodes = valid.len();
        metrics.known_nodes = valid.len();
        metrics.available_nodes = valid.len();
        metrics.discarded_nodes += rejected;
        Ok(valid)
    }

    /// Builds the combined DHT bootstrap list: the 4 standard public DHT routers
    /// plus a bounded sample of the freshest persisted SQLite `dht_nodes`.
    pub fn build_bootstrap_addrs(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut addrs = Vec::new();

        for &(host, port) in DHT_BOOTSTRAP_NODES {
            let formatted = format!("{host}:{port}");
            if seen.insert(formatted.clone()) {
                addrs.push(formatted);
            }
        }

        if let Ok(restored) = self.restore_dht_nodes() {
            for row in restored.into_iter().take(DHT_MAX_BOOTSTRAP_SQLITE_NODES) {
                let formatted = if row.host.contains(':') {
                    format!("[{}]:{}", row.host, row.port)
                } else {
                    format!("{}:{}", row.host, row.port)
                };
                if seen.insert(formatted.clone()) {
                    addrs.push(formatted);
                }
            }
        }

        addrs
    }

    /// Persists a discovered DHT node after validating it is a public (non-private/reserved) IP.
    pub fn record_dht_node(&self, host: &str, port: u16, source: &str) -> AppResult<bool> {
        if !is_valid_dht_node(host, port) {
            let mut metrics = self
                .metrics
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            metrics.discarded_nodes += 1;
            return Ok(false);
        }
        self.dht_repo.upsert(host, port, source)?;
        let mut metrics = self
            .metrics
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        metrics.discovered_nodes += 1;
        metrics.known_nodes += 1;
        metrics.available_nodes += 1;
        Ok(true)
    }

    pub fn dht_metrics(&self) -> DhtMetrics {
        self.metrics
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Lazily initializes the persistent `librqbit::Session` bootstrapped with SQLite `dht_nodes`
    /// plus the standard public DHT routers.
    pub async fn ensure_session(&self) -> AppResult<Arc<Session>> {
        let mut guard = self.session.lock().await;
        if let Some(ref existing) = *guard {
            return Ok(Arc::clone(existing));
        }

        std::fs::create_dir_all(&self.download_dir)?;
        let bootstrap_addrs = self.build_bootstrap_addrs();
        tracing::info!(
            bootstrap_count = bootstrap_addrs.len(),
            dir = %self.download_dir.display(),
            "initializing librqbit BitTorrent session with SQLite + standard DHT bootstrap nodes"
        );

        let opts = SessionOptions {
            dht: Some(DhtSessionConfig {
                bootstrap_addrs: Some(bootstrap_addrs),
                port: None,
                persistence: None,
            }),
            persistence: None,
            fastresume: false,
            disable_trackers: false,
            ..Default::default()
        };

        let session = Session::new_with_opts(self.download_dir.clone(), opts)
            .await
            .map_err(|err| {
                AppError::service_unavailable(format!("Falha ao iniciar sessão BitTorrent: {err}"))
            })?;

        *guard = Some(Arc::clone(&session));
        drop(guard);

        // Periodically sync discovered public DHT routing table nodes back to SQLite `dht_nodes`.
        let engine_clone = self.clone();
        let sess_clone = Arc::clone(&session);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                engine_clone.sync_session_dht_to_sqlite(&sess_clone);
            }
        });

        Ok(session)
    }

    /// Copies live public DHT routing table nodes from `librqbit` into SQLite `dht_nodes`.
    pub fn sync_session_dht_to_sqlite(&self, session: &Session) -> usize {
        let Some(dht) = session.get_dht() else {
            return 0;
        };
        let addrs: Vec<(String, u16)> = dht.with_routing_tables(|v4, v6| {
            v4.iter()
                .chain(v6.iter())
                .map(|node| {
                    let addr = node.addr();
                    (addr.ip().to_string(), addr.port())
                })
                .collect()
        });
        let mut saved = 0usize;
        for (ip, port) in addrs.into_iter().take(DHT_MAX_PERSISTED_NODES) {
            if self.record_dht_node(&ip, port, "dht").unwrap_or(false) {
                saved += 1;
            }
        }
        saved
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

    /// Live opportunistic magnet resolution via `librqbit` (DHT + UDP/HTTP trackers).
    /// Attempts to fetch real metadata and file list within `timeout`; if no peers respond in time,
    /// falls back cleanly to `"declared"` metadata so registration is never blocked.
    #[allow(clippy::too_many_lines)]
    pub async fn resolve_magnet_live(
        &self,
        raw_magnet: &str,
        pagination: Pagination,
        timeout: Duration,
    ) -> AppResult<TorrentResolutionResponse> {
        let parsed = parse_magnet(raw_magnet)?;
        let resolution_id = Uuid::new_v4().to_string();
        let fallback_title = parsed
            .display_name
            .clone()
            .unwrap_or_else(|| parsed.info_hash.clone());

        // Fast path: if this info_hash is already managed in the session, read metadata
        // directly from the handle instead of re-resolving over the swarm.
        let existing_handle = {
            let guard = self.managed.lock().await;
            guard.get(&parsed.info_hash).cloned()
        };
        if let Some(handle) = existing_handle
            && let Ok((resolved_title, all_files)) = handle.with_metadata(|meta| {
                let files: Vec<TorrentFileEntry> = meta
                    .file_infos
                    .iter()
                    .enumerate()
                    .map(|(idx, fi)| {
                        let path = fi.relative_filename.to_string_lossy().into_owned();
                        let name = fi
                            .relative_filename
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&path)
                            .to_owned();
                        TorrentFileEntry {
                            index: idx,
                            name,
                            path,
                            size_bytes: fi.len,
                        }
                    })
                    .collect();
                let title = meta
                    .info
                    .name()
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| fallback_title.clone(), ToOwned::to_owned);
                (title, files)
            })
        {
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
                        info_hash: parsed.info_hash.clone(),
                        title: resolved_title.clone(),
                        files: selected_files,
                    },
                );
            return Ok(TorrentResolutionResponse {
                resolution_id,
                info_hash: parsed.info_hash,
                title: resolved_title,
                metadata_status: "resolved".to_owned(),
                declared_size_bytes: Some(total_size).filter(|&s| s > 0).or(parsed.exact_length),
                files: pagination.response(page_files, total),
            });
        }

        let session = match self.ensure_session().await {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!(error = %err, "BitTorrent session unavailable; falling back to declared metadata");
                return self.resolve_opportunistic(raw_magnet, pagination);
            }
        };

        let opts = AddTorrentOptions {
            list_only: true,
            ..Default::default()
        };
        let canonical_magnet = parsed.canonical_uri();

        let live_result = tokio::time::timeout(
            timeout,
            session.add_torrent(AddTorrent::from_url(&canonical_magnet), Some(opts)),
        )
        .await;

        // Always persist any DHT nodes discovered during lookup.
        let persisted_dht = self.sync_session_dht_to_sqlite(&session);

        match live_result {
            Ok(Ok(AddTorrentResponse::ListOnly(list))) => {
                let mut all_files = Vec::new();
                for (idx, details) in list.info.iter_file_details().enumerate() {
                    let path = details.filename.to_string();
                    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                    all_files.push(TorrentFileEntry {
                        index: idx,
                        name,
                        path,
                        size_bytes: details.len,
                    });
                }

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
                let resolved_title = list
                    .info
                    .name()
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map_or(fallback_title, ToOwned::to_owned);

                tracing::info!(
                    info_hash = %parsed.info_hash,
                    files = selected_files.len(),
                    persisted_dht,
                    "resolved live torrent metadata"
                );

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
                            info_hash: parsed.info_hash.clone(),
                            title: resolved_title.clone(),
                            files: selected_files,
                        },
                    );

                Ok(TorrentResolutionResponse {
                    resolution_id,
                    info_hash: parsed.info_hash,
                    title: resolved_title,
                    metadata_status: "resolved".to_owned(),
                    declared_size_bytes: Some(total_size)
                        .filter(|&s| s > 0)
                        .or(parsed.exact_length),
                    files: pagination.response(page_files, total),
                })
            }
            Ok(Ok(_)) => self.resolve_opportunistic(raw_magnet, pagination),
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "live torrent metadata lookup failed; using declared metadata");
                self.resolve_opportunistic(raw_magnet, pagination)
            }
            Err(_) => {
                tracing::info!(
                    info_hash = %parsed.info_hash,
                    persisted_dht,
                    "live torrent metadata timed out; registering with declared metadata"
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

        let id = Uuid::new_v4().to_string();
        let title = title_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&default_title)
            .to_owned();
        let desc = description.unwrap_or("").to_owned();

        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO torrent_sources(id, info_hash, file_index, magnet, file_path, file_size, title, description) \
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
                "SELECT id, info_hash, file_index, magnet, file_path, file_size, title, description, created_at \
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

    /// Opens a live sequential `BitTorrent` stream via `librqbit` and exposes it on a
    /// localhost HTTP Range endpoint (`http://127.0.0.1:<port>/video`) ready for `ffmpeg`.
    #[allow(clippy::too_many_lines)]
    pub async fn open_http_stream(
        &self,
        raw_magnet: &str,
        preferred_file_index: Option<usize>,
    ) -> AppResult<TorrentHttpStream> {
        let parsed = parse_magnet(raw_magnet)?;
        let session = self.ensure_session().await?;

        // Reuse already-managed torrent handle immediately instead of calling `session.add_torrent`
        // again — `librqbit` unconditionally re-resolves magnet metadata from peers before checking
        // `AlreadyManaged`, which hangs when our session is already connected to the swarm.
        let existing_handle = {
            let guard = self.managed.lock().await;
            guard.get(&parsed.info_hash).cloned()
        };

        let handle: Arc<ManagedTorrent> = if let Some(h) = existing_handle {
            h
        } else {
            let opts = AddTorrentOptions {
                overwrite: true,
                only_files: preferred_file_index.map(|i| vec![i]),
                ..Default::default()
            };
            let canonical_magnet = parsed.canonical_uri();

            let response = tokio::time::timeout(
                Duration::from_secs(45),
                session.add_torrent(AddTorrent::from_url(&canonical_magnet), Some(opts)),
            )
            .await
            .map_err(|_| {
                AppError::service_unavailable(
                    "Tempo limite excedido aguardando metadados/peers do torrent",
                )
            })?
            .map_err(|err| {
                AppError::service_unavailable(format!("Falha ao abrir torrent: {err}"))
            })?;

            let h = match response {
                AddTorrentResponse::Added(_, h) | AddTorrentResponse::AlreadyManaged(_, h) => h,
                AddTorrentResponse::ListOnly(_) => {
                    return Err(AppError::internal(
                        "Sessão retornou ListOnly inesperadamente",
                    ));
                }
            };

            tokio::time::timeout(Duration::from_secs(45), h.wait_until_initialized())
                .await
                .map_err(|_| {
                    AppError::service_unavailable(
                        "Tempo limite excedido aguardando inicialização do torrent",
                    )
                })?
                .map_err(|err| {
                    AppError::service_unavailable(format!("Falha ao inicializar torrent: {err}"))
                })?;

            self.managed
                .lock()
                .await
                .insert(parsed.info_hash.clone(), Arc::clone(&h));
            h
        };

        self.sync_session_dht_to_sqlite(&session);

        let (chosen_idx, file_name, file_size) = handle
            .with_metadata(|meta| {
                if let Some(idx) = preferred_file_index
                    && let Some(fi) = meta.file_infos.get(idx)
                {
                    let name = fi
                        .relative_filename
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("video")
                        .to_owned();
                    return (idx, name, fi.len);
                }

                // Choose the largest video file, or largest file overall if none have video extensions.
                let mut best_video: Option<(usize, String, u64)> = None;
                let mut best_any: Option<(usize, String, u64)> = None;
                for (idx, fi) in meta.file_infos.iter().enumerate() {
                    let name = fi
                        .relative_filename
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("video")
                        .to_owned();
                    if is_video_filename(&name) && best_video.as_ref().is_none_or(|b| fi.len > b.2)
                    {
                        best_video = Some((idx, name.clone(), fi.len));
                    }
                    if best_any.as_ref().is_none_or(|b| fi.len > b.2) {
                        best_any = Some((idx, name, fi.len));
                    }
                }
                best_video
                    .or(best_any)
                    .unwrap_or((0, "video".to_owned(), 0))
            })
            .map_err(|err| {
                AppError::service_unavailable(format!("Metadados indisponíveis: {err}"))
            })?;

        let enabled_files = {
            let mut active = self.active_files.lock().await;
            let set = active.entry(parsed.info_hash.clone()).or_default();
            set.insert(chosen_idx);
            set.clone()
        };
        if let Err(err) = session.update_only_files(&handle, &enabled_files).await {
            tracing::warn!(
                error = %err,
                info_hash = %parsed.info_hash,
                chosen_idx,
                "failed to update torrent only_files selection"
            );
        }
        let _ = session.unpause(&handle).await;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let url = format!("http://127.0.0.1:{port}/video");

        tracing::info!(
            info_hash = %parsed.info_hash,
            chosen_idx,
            file_name = %file_name,
            file_size,
            %url,
            "opened live torrent HTTP Range stream"
        );

        let server_stop = Arc::clone(&stop_flag);
        let server_handle = Arc::clone(&handle);
        tokio::spawn(async move {
            loop {
                if server_stop.load(Ordering::SeqCst) {
                    break;
                }
                let accept_res =
                    tokio::time::timeout(Duration::from_millis(500), listener.accept()).await;
                let Ok(Ok((mut socket, _))) = accept_res else {
                    continue;
                };
                let h = Arc::clone(&server_handle);
                let s_stop = Arc::clone(&server_stop);
                tokio::spawn(async move {
                    if let Err(err) =
                        serve_range_request(&mut socket, h, chosen_idx, file_size, &s_stop).await
                        && err.kind() != std::io::ErrorKind::BrokenPipe
                        && err.kind() != std::io::ErrorKind::ConnectionReset
                    {
                        tracing::warn!(
                            error = %err,
                            file_idx = chosen_idx,
                            "torrent HTTP Range request ended with error"
                        );
                    }
                });
            }
        });

        Ok(TorrentHttpStream {
            url,
            file_name,
            file_size,
            info_hash: parsed.info_hash,
            chosen_idx,
            stop_flag,
            handle,
        })
    }

    /// Computes non-fatal inactivity watchdog recovery backoff (15s base, capped at 120s).
    pub const fn watchdog_backoff_ms(attempt: u32) -> u64 {
        let shift = if attempt > 3 { 3 } else { attempt };
        let ms = TORRENT_INACTIVITY_WATCHDOG_MS << shift;
        if ms > 120_000 { 120_000 } else { ms }
    }
}

async fn serve_range_request(
    socket: &mut tokio::net::TcpStream,
    handle: Arc<ManagedTorrent>,
    file_idx: usize,
    file_size: u64,
    stop_flag: &AtomicBool,
) -> std::io::Result<()> {
    let mut req_buf = vec![0u8; 4096];
    let n = socket.read(&mut req_buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req_text = String::from_utf8_lossy(&req_buf[..n]);
    let is_head = req_text.starts_with("HEAD ");
    let range_header = req_text.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        if k.eq_ignore_ascii_case("range") {
            Some(v.trim().to_owned())
        } else {
            None
        }
    });

    let (start, end, is_partial) = parse_byte_range(range_header.as_deref(), file_size);
    let content_len = if file_size == 0 || start > end {
        0
    } else {
        end - start + 1
    };

    let mut stream = if !is_head && content_len > 0 {
        match handle.stream(file_idx).await {
            Ok(mut s) => {
                if start > 0
                    && let Err(err) = s.seek(SeekFrom::Start(start)).await
                {
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = socket.shutdown().await;
                    return Err(err);
                }
                Some(s)
            }
            Err(err) => {
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                let _ = socket.shutdown().await;
                return Err(std::io::Error::other(err.to_string()));
            }
        }
    } else {
        None
    };

    let header = if is_partial {
        format!(
            "HTTP/1.1 206 Partial Content\r\n\
             Content-Type: application/octet-stream\r\n\
             Accept-Ranges: bytes\r\n\
             Content-Range: bytes {start}-{end}/{file_size}\r\n\
             Content-Length: {content_len}\r\n\
             Connection: close\r\n\r\n"
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: application/octet-stream\r\n\
             Accept-Ranges: bytes\r\n\
             Content-Length: {content_len}\r\n\
             Connection: close\r\n\r\n"
        )
    };
    socket.write_all(header.as_bytes()).await?;
    let Some(ref mut stream) = stream else {
        let _ = socket.shutdown().await;
        return Ok(());
    };

    let mut remaining = content_len;
    let mut chunk = vec![0u8; 64 * 1024];
    while remaining > 0 && !stop_flag.load(Ordering::SeqCst) {
        #[allow(clippy::cast_possible_truncation)]
        let to_read = (remaining as usize).min(chunk.len());
        let read_n = stream.read(&mut chunk[..to_read]).await?;
        if read_n == 0 {
            break;
        }
        socket.write_all(&chunk[..read_n]).await?;
        remaining = remaining.saturating_sub(read_n as u64);
    }
    let _ = socket.shutdown().await;
    Ok(())
}

fn parse_byte_range(header: Option<&str>, file_size: u64) -> (u64, u64, bool) {
    if file_size == 0 {
        return (0, 0, false);
    }
    let Some(raw) = header.and_then(|h| h.strip_prefix("bytes=")) else {
        return (0, file_size - 1, false);
    };
    let Some((start_s, end_s)) = raw.split_once('-') else {
        return (0, file_size - 1, false);
    };
    let (start, end) = if start_s.is_empty() {
        // Suffix range: bytes=-N (last N bytes)
        let suffix = end_s.parse::<u64>().unwrap_or(0);
        if suffix == 0 {
            return (0, file_size - 1, false);
        }
        (file_size.saturating_sub(suffix), file_size - 1)
    } else {
        let start = start_s.parse::<u64>().unwrap_or(0).min(file_size - 1);
        let end = end_s
            .parse::<u64>()
            .ok()
            .map_or(file_size - 1, |e| e.min(file_size - 1));
        (start, end)
    };
    if start > end {
        (0, file_size - 1, false)
    } else {
        (start, end, true)
    }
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
