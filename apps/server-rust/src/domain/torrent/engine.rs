use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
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
    files: Vec<TorrentFileEntry>,
}

#[derive(Clone)]
pub struct TorrentEngine {
    dht_repo: DhtNodeRepository,
    resolutions: Arc<RwLock<HashMap<String, StoredResolution>>>,
    metrics: Arc<RwLock<DhtMetrics>>,
}

impl TorrentEngine {
    pub fn new(db: Database) -> Self {
        Self {
            dht_repo: DhtNodeRepository::new(db),
            resolutions: Arc::new(RwLock::new(HashMap::new())),
            metrics: Arc::new(RwLock::new(DhtMetrics::default())),
        }
    }

    /// Restores valid public DHT nodes from SQLite (Tixati strategy), pruning expired/failing nodes.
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

    /// Opportunistic non-blocking magnet registration:
    /// validates magnet structure & infoHash, and immediately permits registration
    /// with `declared` metadata even when zero peers/trackers are available.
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

        let stored = StoredResolution { files: Vec::new() };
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

    /// Computes non-fatal inactivity watchdog recovery backoff (15s base, capped at 120s).
    pub const fn watchdog_backoff_ms(attempt: u32) -> u64 {
        let shift = if attempt > 3 { 3 } else { attempt };
        let ms = TORRENT_INACTIVITY_WATCHDOG_MS << shift;
        if ms > 120_000 { 120_000 } else { ms }
    }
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
