CREATE TABLE IF NOT EXISTS dht_nodes (
  host TEXT NOT NULL,
  port INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
  source TEXT NOT NULL DEFAULT 'dht',
  first_seen_at TEXT NOT NULL DEFAULT (datetime('now')),
  last_seen_at TEXT NOT NULL DEFAULT (datetime('now')),
  last_restored_at TEXT,
  success_count INTEGER NOT NULL DEFAULT 1,
  failure_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (host, port)
);

CREATE INDEX IF NOT EXISTS idx_dht_nodes_freshness
  ON dht_nodes (last_seen_at DESC, success_count DESC);
