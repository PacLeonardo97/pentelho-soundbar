use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct EventTrigger {
    pub id: i64,
    pub event_type: String,
    pub target_uid: Option<String>,
    pub channel_id: Option<String>,
    pub sound_id: i64,
    pub enabled: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewEventTrigger {
    pub event_type: String,
    pub target_uid: Option<String>,
    pub channel_id: Option<String>,
    pub sound_id: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct EventsRepository {
    db: Database,
}

impl EventsRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn list(&self) -> AppResult<Vec<EventTrigger>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, event_type, target_uid, channel_id, sound_id, enabled, created_at, updated_at \
                 FROM event_triggers ORDER BY id DESC",
            )?;
            let rows = stmt
                .query_map([], map_event_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get(&self, id: i64) -> AppResult<Option<EventTrigger>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, event_type, target_uid, channel_id, sound_id, enabled, created_at, updated_at \
                 FROM event_triggers WHERE id = ?1",
                params![id],
                map_event_row,
            )
            .optional()
        })
    }

    pub fn create(&self, input: &NewEventTrigger) -> AppResult<EventTrigger> {
        let id = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO event_triggers(event_type, target_uid, channel_id, sound_id, enabled) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    input.event_type,
                    input.target_uid.as_deref().filter(|s| !s.is_empty()),
                    input.channel_id.as_deref().filter(|s| !s.is_empty()),
                    input.sound_id,
                    i64::from(input.enabled),
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })?;
        self.get(id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar evento criado"))
    }

    pub fn update(&self, id: i64, input: &NewEventTrigger) -> AppResult<EventTrigger> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE event_triggers SET event_type = ?1, target_uid = ?2, channel_id = ?3, \
                 sound_id = ?4, enabled = ?5, updated_at = CURRENT_TIMESTAMP WHERE id = ?6",
                params![
                    input.event_type,
                    input.target_uid.as_deref().filter(|s| !s.is_empty()),
                    input.channel_id.as_deref().filter(|s| !s.is_empty()),
                    input.sound_id,
                    i64::from(input.enabled),
                    id,
                ],
            )?;
            Ok(())
        })?;
        self.get(id)?
            .ok_or_else(|| AppError::not_found("Evento não encontrado"))
    }

    pub fn delete(&self, id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute("DELETE FROM event_triggers WHERE id = ?1", params![id])?;
            Ok(())
        })
    }
}

fn map_event_row(row: &Row<'_>) -> rusqlite::Result<EventTrigger> {
    Ok(EventTrigger {
        id: row.get(0)?,
        event_type: row.get(1)?,
        target_uid: row.get(2)?,
        channel_id: row.get(3)?,
        sound_id: row.get(4)?,
        enabled: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}
