//! SQLite-backed DHT contact persistence adapter and bootstrap metrics.
use std::net::SocketAddr;
use std::sync::Arc;

use streamforge_rs::CancellationToken;
use streamforge_rs::torrent::dht::{
    Config as DhtConfig, Contacts, DhtDiscoverySnapshot, NodePolicy,
};
use streamforge_rs::torrent::dht_store::{Snapshot, Store, StoreFuture};

use super::{
    AppResult, DHT_BOOTSTRAP_NODES, DHT_MAX_BOOTSTRAP_SQLITE_NODES, DHT_MAX_NODE_AGE_DAYS,
    DHT_MAX_NODE_FAILURES, DHT_MAX_PERSISTED_NODES, DhtMetrics, DhtNodeRepository, DhtNodeRow,
    TorrentEngine, is_valid_dht_node,
};

/// SQLite-backed implementation of Streamforge's generic `dht_store::Store` trait.
/// Persists only validated, genuinely responsive public DHT contacts in `dht_nodes`.
pub struct SqliteDhtStore {
    repo: DhtNodeRepository,
}

impl SqliteDhtStore {
    pub fn new(repo: DhtNodeRepository) -> Self {
        Self { repo }
    }
}

impl Store for SqliteDhtStore {
    fn load<'a>(&'a self, cancel: &'a CancellationToken) -> StoreFuture<'a, Option<Snapshot>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(streamforge_rs::Error::Cancelled);
            }
            if let Err(err) = self
                .repo
                .prune(DHT_MAX_NODE_AGE_DAYS, DHT_MAX_NODE_FAILURES)
            {
                tracing::warn!(error = %err, "failed to prune expired SQLite DHT contacts");
            }
            let rows = self
                .repo
                .list_recent(
                    DHT_MAX_NODE_AGE_DAYS,
                    DHT_MAX_NODE_FAILURES,
                    DHT_MAX_PERSISTED_NODES,
                )
                .map_err(|err| streamforge_rs::Error::Provider(err.to_string()))?;
            let nodes: Vec<SocketAddr> = rows
                .into_iter()
                .filter(|row| is_valid_dht_node(&row.host, row.port))
                .filter_map(|row| {
                    row.host
                        .parse()
                        .ok()
                        .map(|ip| SocketAddr::new(ip, row.port))
                })
                .take(DHT_MAX_BOOTSTRAP_SQLITE_NODES)
                .collect();
            if nodes.is_empty() {
                Ok(None)
            } else {
                Ok(Some(Snapshot { nodes }))
            }
        })
    }

    fn save<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        cancel: &'a CancellationToken,
    ) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(streamforge_rs::Error::Cancelled);
            }
            for addr in snapshot.nodes.iter().take(DHT_MAX_PERSISTED_NODES) {
                let host = addr.ip().to_string();
                let port = addr.port();
                if is_valid_dht_node(&host, port) {
                    self.repo
                        .upsert(&host, port, "dht")
                        .map_err(|err| streamforge_rs::Error::Provider(err.to_string()))?;
                }
            }
            Ok(())
        })
    }
}

impl TorrentEngine {
    /// Builds a Streamforge `Contacts` controller backed by SQLite `dht_nodes`.
    ///
    /// Always attaches the store in public discovery mode — even when `dht_nodes`
    /// is empty — so Streamforge combines the 4 standard public DHT routers with
    /// any restored contacts and persists responsive nodes on checkpoint/shutdown.
    pub fn build_dht_contacts(&self) -> AppResult<Arc<Contacts>> {
        let _ = self.restore_dht_nodes();
        let store = Arc::new(SqliteDhtStore::new(self.dht_repo.clone()));
        Contacts::new(
            store,
            DhtConfig {
                max_nodes: DHT_MAX_PERSISTED_NODES,
                policy: NodePolicy::PublicUnicast,
                ..DhtConfig::default()
            },
        )
        .map(Arc::new)
        .map_err(crate::infrastructure::streamforge_media::media_error)
    }

    /// Synchronizes live Streamforge DHT observability into `DhtMetrics`,
    /// distinguishing known/restored contacts from genuinely responsive nodes.
    pub fn sync_dht_metrics(&self, snapshot: DhtDiscoverySnapshot) {
        let mut metrics = self
            .metrics
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        metrics.configured_routers = snapshot.configured_routers;
        metrics.restored_nodes = snapshot.restored_contacts;
        metrics.discarded_nodes = snapshot.discarded_contacts;
        metrics.routing_table_v4 = snapshot.routing_table_v4;
        metrics.routing_table_v6 = snapshot.routing_table_v6;
        metrics.responsive_nodes = snapshot.responsive_nodes;
        metrics.questionable_nodes = snapshot.questionable_nodes;
        metrics.bad_nodes = snapshot.bad_nodes;
        metrics.outstanding_requests = snapshot.outstanding_requests;
        metrics.known_nodes = snapshot.routing_table_v4 + snapshot.routing_table_v6;
        metrics.available_nodes = snapshot.responsive_nodes;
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
        metrics.discarded_nodes += rejected;
        Ok(valid)
    }

    /// Builds the combined DHT bootstrap list: the 4 standard public DHT routers
    /// plus a bounded sample of the freshest persisted SQLite `dht_nodes`.
    pub fn build_bootstrap_addrs(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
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
        Ok(true)
    }

    pub fn dht_metrics(&self) -> DhtMetrics {
        self.metrics
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
