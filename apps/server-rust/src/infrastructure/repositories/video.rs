use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoItem {
    pub id: String,
    pub title: String,
    pub description: String,
    pub provider: String,
    pub mime_type: String,
    pub duration: f64,
    pub size_bytes: i64,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub thumbnail_url: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct StoredVideo {
    pub item: VideoItem,
    pub stored_filename: String,
}

#[derive(Debug, Clone)]
pub struct NewVideo {
    pub id: String,
    pub title: String,
    pub description: String,
    pub stored_filename: String,
    pub mime_type: String,
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoHistoryItem {
    pub id: String,
    pub video_id: Option<String>,
    pub title: String,
    pub provider: String,
    pub status: String,
    pub error: Option<String>,
    pub played_at: String,
}

#[derive(Debug, Clone)]
pub struct VideoRepository {
    db: Database,
}

impl VideoRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn list(
        &self,
        pagination: Pagination,
        search: Option<&str>,
    ) -> AppResult<PaginatedResponse<VideoItem>> {
        let pattern = search.map(|q| format!("%{}%", q.trim()));
        self.db.with_conn(|conn| {
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM videos WHERE (?1 IS NULL OR title LIKE ?1 OR description LIKE ?1)",
                params![pattern],
                |row| row.get(0),
            )?;
            let limit_i64 = i64::try_from(pagination.limit).unwrap_or(i64::MAX);
            let offset_i64 = i64::try_from(pagination.offset).unwrap_or(i64::MAX);
            let mut stmt = conn.prepare(
                "SELECT id, title, description, stored_filename, mime_type, duration, width, \
                 height, fps, size_bytes, created_at \
                 FROM videos \
                 WHERE (?1 IS NULL OR title LIKE ?1 OR description LIKE ?1) \
                 ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3",
            )?;
            let items = stmt
                .query_map(params![pattern, limit_i64, offset_i64], map_stored_video)?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .map(|s| s.item)
                .collect();
            Ok(pagination.response(items, u64::try_from(total.max(0)).unwrap_or(0)))
        })
    }

    pub fn get(&self, id: &str) -> AppResult<Option<StoredVideo>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, title, description, stored_filename, mime_type, duration, width, \
                 height, fps, size_bytes, created_at \
                 FROM videos WHERE id = ?1",
                params![id],
                map_stored_video,
            )
            .optional()
        })
    }

    pub fn insert(&self, video: &NewVideo) -> AppResult<VideoItem> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO videos(id, title, description, stored_filename, mime_type, duration, \
                 width, height, fps, size_bytes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    video.id,
                    video.title,
                    video.description,
                    video.stored_filename,
                    video.mime_type,
                    video.duration,
                    video.width,
                    video.height,
                    video.fps,
                    video.size_bytes,
                ],
            )?;
            Ok(())
        })?;
        self.get(&video.id)?
            .map(|s| s.item)
            .ok_or_else(|| AppError::internal("Falha ao carregar vídeo criado"))
    }

    pub fn update(
        &self,
        id: &str,
        title: Option<&str>,
        description: Option<&str>,
    ) -> AppResult<VideoItem> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE videos SET title = COALESCE(?1, title), \
                 description = COALESCE(?2, description) WHERE id = ?3",
                params![title, description, id],
            )?;
            Ok(())
        })?;
        self.get(id)?
            .map(|s| s.item)
            .ok_or_else(|| AppError::not_found("Vídeo não encontrado"))
    }

    pub fn delete(&self, id: &str) -> AppResult<Option<StoredVideo>> {
        let existing = self.get(id)?;
        if existing.is_some() {
            self.db.with_conn(|conn| {
                conn.execute("DELETE FROM videos WHERE id = ?1", params![id])?;
                Ok(())
            })?;
        }
        Ok(existing)
    }

    pub fn history(
        &self,
        pagination: Pagination,
    ) -> AppResult<PaginatedResponse<VideoHistoryItem>> {
        self.db.with_conn(|conn| {
            let total: i64 =
                conn.query_row("SELECT COUNT(*) FROM video_history", [], |row| row.get(0))?;
            let limit_i64 = i64::try_from(pagination.limit).unwrap_or(i64::MAX);
            let offset_i64 = i64::try_from(pagination.offset).unwrap_or(i64::MAX);
            let mut stmt = conn.prepare(
                "SELECT id, video_id, title, provider, status, error, played_at \
                 FROM video_history ORDER BY played_at DESC, id DESC LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt
                .query_map(params![limit_i64, offset_i64], |row| {
                    Ok(VideoHistoryItem {
                        id: row.get(0)?,
                        video_id: row.get(1)?,
                        title: row.get(2)?,
                        provider: row.get(3)?,
                        status: row.get(4)?,
                        error: row.get(5)?,
                        played_at: row.get(6)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(pagination.response(rows, u64::try_from(total.max(0)).unwrap_or(0)))
        })
    }
}

fn map_stored_video(row: &Row<'_>) -> rusqlite::Result<StoredVideo> {
    let id: String = row.get(0)?;
    let stored_filename: String = row.get(3)?;
    let thumbnail_url = format!("/api/videos/{id}/thumbnail");

    Ok(StoredVideo {
        item: VideoItem {
            id,
            title: row.get(1)?,
            description: row.get(2)?,
            provider: "local".to_owned(),
            mime_type: row.get(4)?,
            duration: row.get(5)?,
            width: row.get(6)?,
            height: row.get(7)?,
            fps: row.get(8)?,
            size_bytes: row.get(9)?,
            thumbnail_url,
            created_at: row.get(10)?,
        },
        stored_filename,
    })
}
