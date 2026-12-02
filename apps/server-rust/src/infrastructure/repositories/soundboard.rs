use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct Sound {
    pub id: i64,
    pub name: String,
    pub original_filename: String,
    pub stored_filename: String,
    pub file_path: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub duration_ms: Option<i64>,
    pub volume: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewSound {
    pub name: String,
    pub original_filename: String,
    pub stored_filename: String,
    pub file_path: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub duration_ms: i64,
    pub volume: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
pub struct Command {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub trigger: String,
    pub sound_id: i64,
    pub enabled: i64,
    pub cooldown_seconds: i64,
    pub permission: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct NewCommand {
    pub name: String,
    pub description: String,
    pub trigger: String,
    pub sound_id: i64,
    pub enabled: i64,
    pub cooldown_seconds: i64,
    pub permission: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundDependencies {
    pub commands: i64,
    pub events: i64,
}

#[derive(Debug, Clone)]
pub struct SoundboardRepository {
    db: Database,
}

impl SoundboardRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn list_sounds(&self) -> AppResult<Vec<Sound>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, original_filename, stored_filename, file_path, mime_type, \
                 size_bytes, duration_ms, volume, created_at, updated_at \
                 FROM sounds ORDER BY name",
            )?;
            let rows = stmt
                .query_map([], map_sound_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_sound(&self, id: i64) -> AppResult<Option<Sound>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, name, original_filename, stored_filename, file_path, mime_type, \
                 size_bytes, duration_ms, volume, created_at, updated_at \
                 FROM sounds WHERE id = ?1",
                params![id],
                map_sound_row,
            )
            .optional()
        })
    }

    pub fn insert_sound(&self, sound: &NewSound) -> AppResult<Sound> {
        let id = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sounds(name, original_filename, stored_filename, file_path, \
                 mime_type, size_bytes, duration_ms, volume) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    sound.name,
                    sound.original_filename,
                    sound.stored_filename,
                    sound.file_path,
                    sound.mime_type,
                    sound.size_bytes,
                    sound.duration_ms,
                    sound.volume,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })?;
        self.get_sound(id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar som criado"))
    }

    pub fn update_sound(
        &self,
        id: i64,
        name: Option<&str>,
        volume: Option<i64>,
    ) -> AppResult<Option<Sound>> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE sounds SET name = COALESCE(?1, name), volume = COALESCE(?2, volume), \
                 updated_at = CURRENT_TIMESTAMP WHERE id = ?3",
                params![name, volume, id],
            )?;
            Ok(())
        })?;
        self.get_sound(id)
    }

    pub fn count_sound_dependencies(&self, id: i64) -> AppResult<SoundDependencies> {
        self.db.with_conn(|conn| {
            let commands: i64 = conn.query_row(
                "SELECT COUNT(*) FROM commands WHERE sound_id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            let events: i64 = conn.query_row(
                "SELECT COUNT(*) FROM event_triggers WHERE sound_id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            Ok(SoundDependencies { commands, events })
        })
    }

    pub fn delete_sound(&self, id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute("DELETE FROM sounds WHERE id = ?1", params![id])?;
            Ok(())
        })
    }

    pub fn list_commands(&self) -> AppResult<Vec<Command>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, description, trigger, sound_id, enabled, cooldown_seconds, \
                 permission, created_at, updated_at FROM commands ORDER BY name",
            )?;
            let rows = stmt
                .query_map([], map_command_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_command(&self, id: i64) -> AppResult<Option<Command>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, name, description, trigger, sound_id, enabled, cooldown_seconds, \
                 permission, created_at, updated_at FROM commands WHERE id = ?1",
                params![id],
                map_command_row,
            )
            .optional()
        })
    }

    pub fn insert_command(&self, input: &NewCommand) -> AppResult<Command> {
        let id = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO commands(name, description, trigger, sound_id, enabled, \
                 cooldown_seconds, permission) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    input.name,
                    input.description,
                    input.trigger,
                    input.sound_id,
                    input.enabled,
                    input.cooldown_seconds,
                    input.permission,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })?;
        self.get_command(id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar comando criado"))
    }

    pub fn update_command(&self, id: i64, input: &NewCommand) -> AppResult<Command> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE commands SET name = ?1, description = ?2, trigger = ?3, sound_id = ?4, \
                 enabled = ?5, cooldown_seconds = ?6, permission = ?7, \
                 updated_at = CURRENT_TIMESTAMP WHERE id = ?8",
                params![
                    input.name,
                    input.description,
                    input.trigger,
                    input.sound_id,
                    input.enabled,
                    input.cooldown_seconds,
                    input.permission,
                    id,
                ],
            )?;
            Ok(())
        })?;
        self.get_command(id)?
            .ok_or_else(|| AppError::not_found("Comando não encontrado"))
    }

    pub fn delete_command(&self, id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute("DELETE FROM commands WHERE id = ?1", params![id])?;
            Ok(())
        })
    }
}

fn map_sound_row(row: &Row<'_>) -> rusqlite::Result<Sound> {
    Ok(Sound {
        id: row.get(0)?,
        name: row.get(1)?,
        original_filename: row.get(2)?,
        stored_filename: row.get(3)?,
        file_path: row.get(4)?,
        mime_type: row.get(5)?,
        size_bytes: row.get(6)?,
        duration_ms: row.get(7)?,
        volume: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn map_command_row(row: &Row<'_>) -> rusqlite::Result<Command> {
    Ok(Command {
        id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        trigger: row.get(3)?,
        sound_id: row.get(4)?,
        enabled: row.get(5)?,
        cooldown_seconds: row.get(6)?,
        permission: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}
