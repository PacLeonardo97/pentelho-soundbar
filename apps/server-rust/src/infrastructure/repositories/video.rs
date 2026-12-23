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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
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
    pub video: serde_json::Value,
    pub played_at: String,
    pub status: String,
    pub requested_by: String,
    pub target_adapter: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
                "SELECT id, title, description, stored_filename, mime_type, duration_ms, width, \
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
                "SELECT id, title, description, stored_filename, mime_type, duration_ms, width, \
                 height, fps, size_bytes, created_at \
                 FROM videos WHERE id = ?1",
                params![id],
                map_stored_video,
            )
            .optional()
        })
    }

    pub fn insert(&self, video: &NewVideo) -> AppResult<VideoItem> {
        #[allow(clippy::cast_possible_truncation)]
        let duration_ms = if video.duration.is_finite() && video.duration > 0.0 {
            (video.duration * 1000.0).round() as i64
        } else {
            0
        };
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO videos(id, title, description, stored_filename, mime_type, duration_ms, \
                 width, height, fps, size_bytes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    video.id,
                    video.title,
                    video.description,
                    video.stored_filename,
                    video.mime_type,
                    duration_ms,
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
        self.history_for(pagination, None)
    }

    pub fn history_for(
        &self,
        pagination: Pagination,
        target_adapter: Option<crate::domain::history::MediaTarget>,
    ) -> AppResult<PaginatedResponse<VideoHistoryItem>> {
        let history_repo =
            crate::infrastructure::repositories::history::HistoryRepository::new(self.db.clone());
        let page = history_repo.paginate(
            pagination,
            &crate::domain::history::HistoryFilter {
                category: Some(crate::domain::history::HistoryCategory::Video),
                target_adapter,
                ..Default::default()
            },
        )?;
        let rows = page
            .data
            .into_iter()
            .map(|entry| VideoHistoryItem {
                id: entry.id,
                video: entry
                    .metadata
                    .get("video")
                    .cloned()
                    .unwrap_or_else(|| serde_json::json!({ "title": entry.title })),
                played_at: entry.created_at,
                status: entry.status,
                requested_by: entry.requested_by,
                target_adapter: entry.target_adapter,
                error: entry.error_message,
            })
            .collect();
        Ok(PaginatedResponse {
            data: rows,
            meta: page.meta,
        })
    }
}

fn map_stored_video(row: &Row<'_>) -> rusqlite::Result<StoredVideo> {
    let id: String = row.get(0)?;
    let stored_filename: String = row.get(3)?;
    let thumbnail_url = format!("/api/videos/{id}/thumbnail");
    let duration_ms: i64 = row.get(5)?;
    #[allow(clippy::cast_precision_loss)]
    let duration = duration_ms as f64 / 1000.0;

    Ok(StoredVideo {
        item: VideoItem {
            id,
            title: row.get(1)?,
            description: row.get(2)?,
            provider: "local".to_owned(),
            mime_type: row.get(4)?,
            duration,
            width: row.get(6)?,
            height: row.get(7)?,
            fps: row.get(8)?,
            size_bytes: row.get(9)?,
            thumbnail_url,
            created_at: row.get(10)?,
            source_url: None,
        },
        stored_filename,
    })
}
