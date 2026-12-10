//! DHT persistence, bootstrap and session lifecycle.
use super::{
    AppError, AppResult, Arc, DHT_BOOTSTRAP_NODES, DHT_MAX_BOOTSTRAP_SQLITE_NODES,
    DHT_MAX_NODE_AGE_DAYS, DHT_MAX_NODE_FAILURES, DHT_MAX_PERSISTED_NODES, DhtMetrics, DhtNodeRow,
    DhtSessionConfig, Duration, HashSet, Session, SessionOptions, TorrentEngine, is_valid_dht_node,
};

impl TorrentEngine {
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
}
