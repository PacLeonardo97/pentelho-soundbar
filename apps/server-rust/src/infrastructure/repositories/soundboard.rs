use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::domain::history::MediaTarget;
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

#[derive(Debug, Clone)]
pub struct SoundboardRepository {
    db: Database,
}

impl SoundboardRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn list_sounds(&self) -> AppResult<Vec<Sound>> {
        self.list_sounds_for(None)
    }

    pub fn list_sounds_for(&self, target: Option<MediaTarget>) -> AppResult<Vec<Sound>> {
        let Some(target) = target else {
            return self.db.with_read_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, original_filename, stored_filename, file_path, mime_type, \
                     size_bytes, duration_ms, volume, created_at, updated_at \
                     FROM sounds ORDER BY name",
                )?;
                let rows = stmt
                    .query_map([], map_sound_row)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            });
        };
        let target_str = target.as_str();
        self.db.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.name, s.original_filename, s.stored_filename, s.file_path, \
                 s.mime_type, s.size_bytes, s.duration_ms, \
                 COALESCE(sav.volume, s.volume) AS volume, s.created_at, s.updated_at \
                 FROM sounds s \
                 LEFT JOIN sound_adapter_volumes sav \
                   ON sav.sound_id = s.id AND sav.target_adapter = ?1 \
                 ORDER BY s.name",
            )?;
            let rows = stmt
                .query_map(params![target_str], map_sound_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_sound_volume_for(&self, id: i64, target: MediaTarget) -> AppResult<Option<i64>> {
        let target_str = target.as_str();
        self.db.with_read_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(sav.volume, s.volume) \
                 FROM sounds s \
                 LEFT JOIN sound_adapter_volumes sav \
                   ON sav.sound_id = s.id AND sav.target_adapter = ?2 \
                 WHERE s.id = ?1",
                params![id, target_str],
                |row| row.get(0),
            )
            .optional()
        })
    }

    pub fn get_sound(&self, id: i64) -> AppResult<Option<Sound>> {
        self.db.with_read_conn(|conn| {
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
        self.update_sound_for(id, name, volume, None)
    }

    pub fn update_sound_for(
        &self,
        id: i64,
        name: Option<&str>,
        volume: Option<i64>,
        target: Option<MediaTarget>,
    ) -> AppResult<Option<Sound>> {
        self.db.with_conn(|conn| {
            if let Some(target_adapter) = target {
                if let Some(name) = name {
                    conn.execute(
                        "UPDATE sounds SET name = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                        params![name, id],
                    )?;
                }
                if let Some(vol) = volume {
                    conn.execute(
                        "INSERT INTO sound_adapter_volumes (sound_id, target_adapter, volume, updated_at) \
                         VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) \
                         ON CONFLICT(sound_id, target_adapter) DO UPDATE SET \
                           volume = excluded.volume, \
                           updated_at = excluded.updated_at",
                        params![id, target_adapter.as_str(), vol],
                    )?;
                    if target_adapter == MediaTarget::TeamSpeak {
                        conn.execute(
                            "UPDATE sounds SET volume = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                            params![vol, id],
                        )?;
                    }
                }
            } else {
                conn.execute(
                    "UPDATE sounds SET name = COALESCE(?1, name), volume = COALESCE(?2, volume), \
                     updated_at = CURRENT_TIMESTAMP WHERE id = ?3",
                    params![name, volume, id],
                )?;
            }
            Ok(())
        })?;
        let mut sound = self.get_sound(id)?;
        if let (Some(s), Some(t)) = (sound.as_mut(), target)
            && let Some(effective) = self.get_sound_volume_for(id, t)?
        {
            s.volume = effective;
        }
        Ok(sound)
    }

    pub fn delete_sound_file(&self, id: i64, root: &std::path::Path) -> AppResult<()> {
        use crate::shared::security::assert_scoped_path;
        use std::{fs, io::ErrorKind};

        self.db.with_app_conn(|conn| {
            let transaction = conn.unchecked_transaction()?;
            let filename: String = transaction
                .query_row("SELECT file_path FROM sounds WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()?
                .ok_or_else(|| AppError::not_found("Som não encontrado"))?;
            let dependencies: i64 = transaction.query_row(
                "SELECT (SELECT COUNT(*) FROM commands WHERE sound_id = ?1)
                          + (SELECT COUNT(*) FROM event_triggers WHERE sound_id = ?1)",
                [id],
                |row| row.get(0),
            )?;
            if dependencies > 0 {
                return Err(AppError::conflict(
                    "Som possui comandos ou eventos associados",
                ));
            }

            let original = root.join(filename);
            assert_scoped_path(root, &original)?;
            let staged = root.join(format!(".sound-delete-{id}"));
            assert_scoped_path(root, &staged)?;
            transaction.execute("DELETE FROM sounds WHERE id = ?1", [id])?;

            let staged_exists = match fs::symlink_metadata(&staged) {
                Ok(meta) if meta.is_file() => true,
                Ok(_) => return Err(AppError::conflict("Arquivo de recuperação inválido")),
                Err(error) if error.kind() == ErrorKind::NotFound => false,
                Err(error) => return Err(error.into()),
            };
            let has_file = match fs::symlink_metadata(&original) {
                Ok(meta) if meta.is_file() && !staged_exists => {
                    fs::rename(&original, &staged)?;
                    true
                }
                Ok(_) => {
                    return Err(AppError::conflict(
                        "Arquivo do som ou estado de recuperação inválido",
                    ));
                }
                Err(error) if error.kind() == ErrorKind::NotFound => staged_exists,
                Err(error) => return Err(error.into()),
            };

            if let Err(error) = transaction.commit() {
                if has_file {
                    fs::rename(&staged, &original)?;
                }
                return Err(error.into());
            }
            if has_file {
                fs::remove_file(&staged)?;
            }
            Ok(())
        })
    }

    pub fn list_commands(&self) -> AppResult<Vec<Command>> {
        self.db.with_read_conn(|conn| {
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
        self.db.with_read_conn(|conn| {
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
        let id = self
            .db
            .with_conn(|conn| {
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
            })
            .map_err(map_command_constraint_error)?;
        self.get_command(id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar comando criado"))
    }

    pub fn update_command(&self, id: i64, input: &NewCommand) -> AppResult<Command> {
        self.db
            .with_conn(|conn| {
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
            })
            .map_err(map_command_constraint_error)?;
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

fn map_command_constraint_error(err: AppError) -> AppError {
    if let AppError::Database(rusqlite::Error::SqliteFailure(sqlite_err, _)) = &err
        && sqlite_err.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return AppError::conflict("Já existe um comando com este gatilho");
    }
    err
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
