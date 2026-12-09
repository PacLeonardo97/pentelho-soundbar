use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::shared::error::AppResult;

const MIGRATION_001: &str = include_str!("../../migrations/001_initial.sql");
const MIGRATION_002: &str = include_str!("../../migrations/002_music.sql");
const MIGRATION_003: &str = include_str!("../../migrations/003_music_history_requests.sql");
const MIGRATION_004: &str = include_str!("../../migrations/004_video_library.sql");
const MIGRATION_005: &str = include_str!("../../migrations/005_video_collections.sql");
const MIGRATION_006: &str = include_str!("../../migrations/006_history.sql");
const MIGRATION_007: &str = include_str!("../../migrations/007_torrent_sources.sql");
const MIGRATION_008: &str = include_str!("../../migrations/008_unified_queue.sql");
const MIGRATION_009: &str = include_str!("../../migrations/009_dht_nodes.sql");

#[derive(Debug, Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::initialize(conn)
    }

    pub fn open_in_memory() -> AppResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::initialize(conn)
    }

    fn initialize(mut conn: Connection) -> AppResult<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;

        conn.execute_batch(MIGRATION_001)?;
        conn.execute("INSERT OR IGNORE INTO migrations(version) VALUES (1)", [])?;

        let migrations: &[(i64, &str)] = &[
            (2, MIGRATION_002),
            (3, MIGRATION_003),
            (4, MIGRATION_004),
            (5, MIGRATION_005),
            (6, MIGRATION_006),
            (7, MIGRATION_007),
            (8, MIGRATION_008),
            (9, MIGRATION_009),
            (
                10,
                include_str!("../../migrations/010_hardware_capabilities.sql"),
            ),
            (11, include_str!("../../migrations/011_voice_triggers.sql")),
            (
                12,
                include_str!("../../migrations/012_voice_triggers_seed.sql"),
            ),
            (
                13,
                include_str!("../../migrations/013_voice_trigger_unified_history.sql"),
            ),
            (
                14,
                include_str!("../../migrations/014_voice_unrecognized_response.sql"),
            ),
            (
                15,
                include_str!("../../migrations/015_voice_trigger_confirmation_templates.sql"),
            ),
            (
                16,
                include_str!("../../migrations/016_voice_whisper_multilingual.sql"),
            ),
        ];

        for &(version, sql) in migrations {
            let applied: Option<i64> = conn
                .query_row(
                    "SELECT version FROM migrations WHERE version = ?1",
                    [version],
                    |row| row.get(0),
                )
                .ok();
            if applied.is_none() {
                let tx = conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.execute("INSERT INTO migrations(version) VALUES (?1)", [version])?;
                tx.commit()?;
            }
        }

        conn.execute(
            "UPDATE music_history SET status='interrupted', error_message='Reprodução interrompida pela reinicialização' WHERE status='playing'",
            [],
        )?;
        conn.execute(
            "UPDATE playback_history SET status='interrupted', error_message='Reprodução interrompida pela reinicialização' WHERE status='playing'",
            [],
        )?;
        conn.execute(
            "UPDATE video_history SET status='stopped', error='Reprodução interrompida pela reinicialização' WHERE status='playing'",
            [],
        )?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> AppResult<T> {
        let guard = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(f(&guard)?)
    }

    pub fn with_app_conn<T>(&self, f: impl FnOnce(&Connection) -> AppResult<T>) -> AppResult<T> {
        let guard = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&guard)
    }

    pub fn is_ready(&self) -> bool {
        self.with_conn(|conn| conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0)))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_all_16_migrations_idempotently() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("soundbot.sqlite");

        let db1 = Database::open(&db_path).expect("first open");
        assert!(db1.is_ready());
        let count: i64 = db1
            .with_conn(|c| c.query_row("SELECT COUNT(*) FROM migrations", [], |r| r.get(0)))
            .expect("migrations count");
        assert_eq!(count, 16);
        drop(db1);

        // Re-opening existing DB must be completely idempotent and preserve data.
        let db2 = Database::open(&db_path).expect("second open");
        assert!(db2.is_ready());
        let dht_table_exists: i64 = db2
            .with_conn(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='dht_nodes'",
                    [],
                    |r| r.get(0),
                )
            })
            .expect("dht_nodes check");
        assert_eq!(dht_table_exists, 1);
    }
}
