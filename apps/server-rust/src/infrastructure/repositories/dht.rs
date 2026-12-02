use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};

use crate::infrastructure::db::Database;
use crate::shared::error::AppResult;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DhtNodeRow {
    pub host: String,
    pub port: u16,
    pub source: String,
    pub success_count: i64,
    pub failure_count: i64,
    pub last_seen_at: String,
}

#[derive(Debug, Clone)]
pub struct DhtNodeRepository {
    db: Database,
}

impl DhtNodeRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn upsert(&self, host: &str, port: u16, source: &str) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO dht_nodes(host, port, source, last_seen_at, success_count, failure_count) \
                 VALUES (?1, ?2, ?3, datetime('now'), 1, 0) \
                 ON CONFLICT(host, port) DO UPDATE SET \
                   source = excluded.source, \
                   last_seen_at = datetime('now'), \
                   success_count = dht_nodes.success_count + 1, \
                   failure_count = 0",
                params![host, i64::from(port), source],
            )?;
            Ok(())
        })
    }

    pub fn list_recent(
        &self,
        max_age_days: i64,
        max_failures: i64,
        limit: usize,
    ) -> AppResult<Vec<DhtNodeRow>> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let age_expr = format!("-{max_age_days} days");
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT host, port, source, success_count, failure_count, last_seen_at \
                 FROM dht_nodes \
                 WHERE last_seen_at >= datetime('now', ?1) AND failure_count < ?2 \
                 ORDER BY last_seen_at DESC, success_count DESC LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(params![age_expr, max_failures, limit_i64], map_dht_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn prune(&self, max_age_days: i64, max_failures: i64) -> AppResult<usize> {
        let age_expr = format!("-{max_age_days} days");
        self.db.with_conn(|conn| {
            let deleted = conn.execute(
                "DELETE FROM dht_nodes WHERE last_seen_at < datetime('now', ?1) OR failure_count >= ?2",
                params![age_expr, max_failures],
            )?;
            Ok(deleted)
        })
    }
}

fn map_dht_row(row: &Row<'_>) -> rusqlite::Result<DhtNodeRow> {
    let port_i64: i64 = row.get(1)?;
    Ok(DhtNodeRow {
        host: row.get(0)?,
        port: u16::try_from(port_i64).unwrap_or(0),
        source: row.get(2)?,
        success_count: row.get(3)?,
        failure_count: row.get(4)?,
        last_seen_at: row.get(5)?,
    })
}
