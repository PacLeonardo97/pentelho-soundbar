use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::shared::error::{AppError, AppResult};

pub const BASELINE_ID: &str = "v2-unified-baseline";
const MIGRATION_001: &str = include_str!("../../migrations/001_initial.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_voice_engine.sql");
const MIGRATION_003: &str = include_str!("../../migrations/003_voice_commercial_tts.sql");
const MIGRATION_004: &str = include_str!("../../migrations/004_voice_native_kws.sql");

const MIGRATION_005: &str = include_str!("../../migrations/005_discord_guilds.sql");
const MIGRATION_006: &str = include_str!("../../migrations/006_media_target_adapter.sql");
const MIGRATION_007: &str = include_str!("../../migrations/007_adapter_volumes.sql");
const MIGRATION_008: &str = include_str!("../../migrations/008_host_admin_state.sql");

/// Incremental migrations after the consolidated v2 baseline.
const INCREMENTAL_MIGRATIONS: &[(i64, &str)] = &[
    (2, MIGRATION_002),
    (3, MIGRATION_003),
    (4, MIGRATION_004),
    (5, MIGRATION_005),
    (6, MIGRATION_006),
    (7, MIGRATION_007),
    (8, MIGRATION_008),
];

const READER_POOL_SIZE: usize = 4;

/// Atomic counters for locked SQLite operation scopes (each unit represents one
/// `with_conn`/`with_read_conn` scope rather than individual SQL statements).
#[derive(Debug, Default)]
struct DatabaseMetrics {
    db_operations: AtomicU64,
    read_operations: AtomicU64,
    write_operations: AtomicU64,
    mutex_wait_ns: AtomicU64,
    mutex_hold_ns: AtomicU64,
    mutex_contentions: AtomicU64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseMetricsSnapshot {
    /// Total locked SQLite operation scopes executed (read + write).
    pub db_operations_total: u64,
    /// Total locked read-only operation scopes executed.
    pub read_operations_total: u64,
    /// Total locked read/write operation scopes executed on the writer connection.
    pub write_operations_total: u64,
    pub mutex_wait_ms_total: f64,
    pub mutex_hold_ms_total: f64,
    pub mutex_contentions_total: u64,
    pub reader_pool_size: usize,
}

#[derive(Debug, Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    readers: Arc<Vec<Mutex<Connection>>>,
    next_reader: Arc<AtomicUsize>,
    metrics: Arc<DatabaseMetrics>,
}

impl Database {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let mut db = Self::initialize(conn)?;
        let mut readers = Vec::with_capacity(READER_POOL_SIZE);
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        for _ in 0..READER_POOL_SIZE {
            if let Ok(reader) = Connection::open_with_flags(path, flags) {
                let _ = reader.pragma_update(None, "query_only", "ON");
                let _ = reader.pragma_update(None, "busy_timeout", 5000);
                let _ = reader.pragma_update(None, "temp_store", "MEMORY");
                let _ = reader.pragma_update(None, "cache_size", -8000);
                readers.push(Mutex::new(reader));
            }
        }
        db.readers = Arc::new(readers);
        Ok(db)
    }

    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::initialize(conn)
    }

    fn initialize(mut conn: Connection) -> AppResult<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;

        // Detect an incompatible legacy database (old `migrations` table without `schema_migrations`).
        let has_legacy_migrations: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'migrations'",
            [],
            |row| row.get(0),
        )?;
        let has_schema_migrations: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |row| row.get(0),
        )?;
        if has_legacy_migrations > 0 && has_schema_migrations == 0 {
            return Err(AppError::internal(
                "Banco de dados legado detectado (schema v1). Remova o arquivo SQLite antigo para inicializar a nova baseline v2-unified-baseline.",
            ));
        }

        let baseline_checksum = sql_checksum(MIGRATION_001);
        if has_schema_migrations == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch(MIGRATION_001)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, baseline_id, checksum) VALUES (1, ?1, ?2)",
                params![BASELINE_ID, baseline_checksum],
            )?;
            tx.commit()?;
        } else {
            let existing_baseline: String = conn.query_row(
                "SELECT baseline_id FROM schema_migrations WHERE version = 1",
                [],
                |row| row.get(0),
            )?;
            if existing_baseline != BASELINE_ID {
                return Err(AppError::internal(format!(
                    "Baseline incompatível no banco de dados: esperado '{BASELINE_ID}', encontrado '{existing_baseline}'"
                )));
            }
        }

        for &(version, sql) in INCREMENTAL_MIGRATIONS {
            let applied: Option<i64> = conn
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    [version],
                    |row| row.get(0),
                )
                .ok();
            if applied.is_none() {
                let checksum = sql_checksum(sql);
                let tx = conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, baseline_id, checksum) VALUES (?1, ?2, ?3)",
                    params![version, BASELINE_ID, checksum],
                )?;
                tx.commit()?;
            }
        }

        // Single startup recovery query on the unified history table.
        conn.execute(
            "UPDATE history \
             SET status = 'interrupted', \
                 error_message = 'Reprodução interrompida pela reinicialização', \
                 completed_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE status = 'playing'",
            [],
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Vec::new()),
            next_reader: Arc::new(AtomicUsize::new(0)),
            metrics: Arc::new(DatabaseMetrics::default()),
        })
    }

    fn lock_measured<'a>(
        &self,
        mutex: &'a Mutex<Connection>,
    ) -> (std::sync::MutexGuard<'a, Connection>, Instant) {
        let wait_start = Instant::now();
        let guard = match mutex.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::WouldBlock) => {
                self.metrics
                    .mutex_contentions
                    .fetch_add(1, Ordering::Relaxed);
                mutex
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            }
            Err(std::sync::TryLockError::Poisoned(err)) => err.into_inner(),
        };
        let wait_ns = u64::try_from(wait_start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.metrics
            .mutex_wait_ns
            .fetch_add(wait_ns, Ordering::Relaxed);
        (guard, Instant::now())
    }

    fn finish_measured(&self, hold_start: Instant, is_read: bool) {
        let hold_ns = u64::try_from(hold_start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.metrics
            .mutex_hold_ns
            .fetch_add(hold_ns, Ordering::Relaxed);
        self.metrics.db_operations.fetch_add(1, Ordering::Relaxed);
        if is_read {
            self.metrics.read_operations.fetch_add(1, Ordering::Relaxed);
        } else {
            self.metrics
                .write_operations
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> AppResult<T> {
        let (guard, hold_start) = self.lock_measured(&self.conn);
        let result = f(&guard);
        drop(guard);
        self.finish_measured(hold_start, false);
        Ok(result?)
    }

    pub fn with_app_conn<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let (guard, hold_start) = self.lock_measured(&self.conn);
        let result = f(&guard);
        drop(guard);
        self.finish_measured(hold_start, false);
        result
    }

    /// Executes a read-only query against a pooled WAL reader connection when
    /// available, falling back to the primary connection for `:memory:` DBs.
    pub fn with_read_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> AppResult<T> {
        let target = if self.readers.is_empty() {
            &self.conn
        } else {
            let idx = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
            &self.readers[idx]
        };
        let (guard, hold_start) = self.lock_measured(target);
        let result = f(&guard);
        drop(guard);
        self.finish_measured(hold_start, true);
        Ok(result?)
    }

    pub fn with_read_app_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> AppResult<T>,
    ) -> AppResult<T> {
        let target = if self.readers.is_empty() {
            &self.conn
        } else {
            let idx = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
            &self.readers[idx]
        };
        let (guard, hold_start) = self.lock_measured(target);
        let result = f(&guard);
        drop(guard);
        self.finish_measured(hold_start, true);
        result
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn metrics(&self) -> DatabaseMetricsSnapshot {
        let wait_ns = self.metrics.mutex_wait_ns.load(Ordering::Relaxed);
        let hold_ns = self.metrics.mutex_hold_ns.load(Ordering::Relaxed);
        DatabaseMetricsSnapshot {
            db_operations_total: self.metrics.db_operations.load(Ordering::Relaxed),
            read_operations_total: self.metrics.read_operations.load(Ordering::Relaxed),
            write_operations_total: self.metrics.write_operations.load(Ordering::Relaxed),
            mutex_wait_ms_total: wait_ns as f64 / 1_000_000.0,
            mutex_hold_ms_total: hold_ns as f64 / 1_000_000.0,
            mutex_contentions_total: self.metrics.mutex_contentions.load(Ordering::Relaxed),
            reader_pool_size: self.readers.len(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.with_read_conn(|conn| conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0)))
            .is_ok()
    }
}

fn sql_checksum(sql: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(sql.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_kws_migration_preserves_existing_settings_and_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("upgrade.sqlite");
        let connection = Connection::open(&path).unwrap();
        for (version, sql) in [(1, MIGRATION_001), (2, MIGRATION_002), (3, MIGRATION_003)] {
            connection.execute_batch(sql).unwrap();
            connection.execute("INSERT INTO schema_migrations(version, baseline_id, checksum) VALUES (?1, ?2, ?3)", params![version, BASELINE_ID, sql_checksum(sql)]).unwrap();
        }
        connection.execute("UPDATE voice_settings SET wake_word = 'Minha palavra', tts_provider = 'elevenlabs', tts_model = 'custom', tts_fallback_enabled = 0, max_concurrent_sessions = 7", []).unwrap();
        connection.execute("INSERT INTO voice_provider_configs(category, provider_id, config_json) VALUES ('tts', 'elevenlabs', '{\"apiKey\":\"test-secret\"}')", []).unwrap();
        let mut statement = connection.prepare("SELECT * FROM voice_settings").unwrap();
        let columns = statement.column_count();
        let before: Vec<rusqlite::types::Value> = statement
            .query_row([], |row| (0..columns).map(|index| row.get(index)).collect())
            .unwrap();
        drop(statement);
        drop(connection);
        let database = Database::open(&path).unwrap();
        database.with_conn(|connection| {
            let after: Vec<rusqlite::types::Value> = connection.query_row("SELECT * FROM voice_settings", [], |row| (0..columns).map(|index| row.get(index)).collect())?;
            assert_eq!(before, after);
            let credentials: String = connection.query_row("SELECT config_json FROM voice_provider_configs", [], |row| row.get(0))?;
            assert!(credentials.contains("test-secret"));
            connection.execute("UPDATE voice_settings SET wake_word_provider = 'native_kws', wake_word_model = 'pentelho.wav'", [])?;
            Ok(())
        }).unwrap();
        drop(database);
        assert!(Database::open(&path).unwrap().is_ready());
    }

    #[test]
    fn initializes_v2_baseline_idempotently_with_no_legacy_tables_or_triggers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("soundbot.sqlite");

        let db1 = Database::open(&db_path).expect("first open");
        assert!(db1.is_ready());

        db1.with_conn(|c| {
            let (count, baseline): (i64, String) = c.query_row(
                "SELECT COUNT(*), MIN(baseline_id) FROM schema_migrations",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(
                count,
                1 + i64::try_from(INCREMENTAL_MIGRATIONS.len()).unwrap_or(0)
            );
            assert_eq!(baseline, BASELINE_ID);

            // Verify all definitive tables exist (baseline + incremental voice engine table).
            let expected_tables = [
                "schema_migrations",
                "settings",
                "users",
                "sounds",
                "music_tracks",
                "videos",
                "torrent_sources",
                "music_playlists",
                "music_playlist_tracks",
                "music_favorites",
                "commands",
                "event_triggers",
                "voice_triggers",
                "voice_settings",
                "voice_provider_configs",
                "media_queue",
                "history",
                "dht_nodes",
                "hardware_capabilities",
            ];
            for table in expected_tables {
                let exists: i64 = c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |r| r.get(0),
                )?;
                assert_eq!(exists, 1, "expected definitive table '{table}' to exist");
            }

            // Verify legacy tables are completely absent.
            for legacy in [
                "migrations",
                "playback_history",
                "music_history",
                "video_history",
                "voice_trigger_history",
                "history_entries",
                "video_queue",
            ] {
                let exists: i64 = c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [legacy],
                    |r| r.get(0),
                )?;
                assert_eq!(exists, 0, "legacy table '{legacy}' must not exist");
            }

            // Verify zero SQL triggers exist.
            let trigger_count: i64 = c.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(trigger_count, 0, "no SQL sync triggers may exist");

            // Verify PRAGMA foreign_keys = ON and integrity_check = ok.
            let fk: i64 = c.pragma_query_value(None, "foreign_keys", |r| r.get(0))?;
            assert_eq!(fk, 1);
            let integrity: String = c.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
            assert_eq!(integrity, "ok");

            // Verify EXPLAIN QUERY PLAN uses indexes on history & media_queue.
            let mut stmt = c.prepare(
                "EXPLAIN QUERY PLAN SELECT id FROM history WHERE category = 'music' ORDER BY created_at DESC, id DESC LIMIT 20",
            )?;
            let plans: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(3))?
                .collect::<Result<_, _>>()?;
            assert!(
                plans.iter().any(|p| p.contains("idx_history_category_created")),
                "expected history category query to use idx_history_category_created, got {plans:?}"
            );

            Ok(())
        })
        .expect("baseline verification");

        drop(db1);

        // Re-opening existing DB must be completely idempotent.
        let db2 = Database::open(&db_path).expect("second open");
        assert!(db2.is_ready());
    }
}
