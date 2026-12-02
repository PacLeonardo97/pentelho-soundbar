use std::collections::HashSet;

use rand::Rng;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

pub const MAX_UNIFIED_QUEUE_SIZE: usize = 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MediaQueueRequestContext {
    pub requested_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_name: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaQueueRecord {
    pub id: String,
    pub kind: String,
    pub payload: Value,
    pub request: MediaQueueRequestContext,
}

#[derive(Debug, Clone)]
pub struct MediaQueueRepository {
    db: Database,
}

impl MediaQueueRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn count(&self) -> AppResult<usize> {
        self.db.with_app_conn(count_in_conn)
    }

    pub fn add(&self, record: &MediaQueueRecord, front: bool, limit: usize) -> AppResult<()> {
        let payload_json = serde_json::to_string(&record.payload)?;
        let request_json = serde_json::to_string(&record.request)?;
        self.db.with_app_conn(|conn| {
            let current = count_in_conn(conn)?;
            if current >= limit {
                return Err(AppError::conflict("Fila de reprodução cheia"));
            }
            let tx = conn.unchecked_transaction()?;
            let position: i64 = if front {
                tx.execute("UPDATE media_queue SET position = position + 1", [])?;
                0
            } else {
                tx.query_row(
                    "SELECT COALESCE(MAX(position), -1) + 1 FROM media_queue",
                    [],
                    |row| row.get(0),
                )?
            };
            tx.execute(
                "INSERT INTO media_queue(id, kind, position, payload_json, request_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![record.id, record.kind, position, payload_json, request_json],
            )?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn entries(&self) -> AppResult<Vec<MediaQueueRecord>> {
        self.db.with_app_conn(entries_in_conn)
    }

    pub fn peek(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.db.with_app_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT id, kind, payload_json, request_json FROM media_queue \
                     ORDER BY position ASC, id ASC LIMIT 1",
                    [],
                    parse_queue_row,
                )
                .optional()?)
        })
    }

    pub fn take_next_audio(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let next = tx
                .query_row(
                    "SELECT id, kind, payload_json, request_json FROM media_queue \
                     WHERE kind IN ('sound', 'music') \
                     ORDER BY position ASC, id ASC LIMIT 1",
                    [],
                    parse_queue_row,
                )
                .optional()?;
            if let Some(ref record) = next {
                tx.execute("DELETE FROM media_queue WHERE id = ?1", params![record.id])?;
            }
            tx.commit()?;
            Ok(next)
        })
    }

    pub fn take_next_video(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let next = tx
                .query_row(
                    "SELECT id, kind, payload_json, request_json FROM media_queue \
                     WHERE kind = 'video' \
                     ORDER BY position ASC, id ASC LIMIT 1",
                    [],
                    parse_queue_row,
                )
                .optional()?;
            if let Some(ref record) = next {
                tx.execute("DELETE FROM media_queue WHERE id = ?1", params![record.id])?;
            }
            tx.commit()?;
            Ok(next)
        })
    }

    pub fn remove(&self, id: &str) -> AppResult<Option<MediaQueueRecord>> {
        self.db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let existing = tx
                .query_row(
                    "SELECT id, kind, payload_json, request_json FROM media_queue WHERE id = ?1",
                    params![id],
                    parse_queue_row,
                )
                .optional()?;
            if existing.is_some() {
                tx.execute("DELETE FROM media_queue WHERE id = ?1", params![id])?;
            }
            tx.commit()?;
            Ok(existing)
        })
    }

    pub fn clear(&self) -> AppResult<Vec<MediaQueueRecord>> {
        self.db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let existing = entries_in_conn(&tx)?;
            tx.execute("DELETE FROM media_queue", [])?;
            tx.commit()?;
            Ok(existing)
        })
    }

    pub fn reorder(&self, ids: &[String]) -> AppResult<()> {
        self.db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let current: HashSet<String> =
                entries_in_conn(&tx)?.into_iter().map(|r| r.id).collect();
            let unique_input: HashSet<&String> = ids.iter().collect();
            if ids.len() != current.len()
                || unique_input.len() != ids.len()
                || ids.iter().any(|id| !current.contains(id))
            {
                return Err(AppError::conflict(
                    "A fila mudou; atualize antes de reordenar",
                ));
            }
            for (index, id) in ids.iter().enumerate() {
                let pos = i64::try_from(index).unwrap_or(i64::MAX);
                tx.execute(
                    "UPDATE media_queue SET position = ?1 WHERE id = ?2",
                    params![pos, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn shuffle(&self) -> AppResult<()> {
        let mut ids: Vec<String> = self.entries()?.into_iter().map(|item| item.id).collect();
        let mut rng = rand::rng();
        for i in (1..ids.len()).rev() {
            let j = rng.random_range(0..=i);
            ids.swap(i, j);
        }
        self.reorder(&ids)
    }

    pub fn list(&self, pagination: Pagination) -> AppResult<PaginatedResponse<Value>> {
        self.db.with_app_conn(|conn| {
            let total = u64::try_from(count_in_conn(conn)?).unwrap_or(0);
            let limit_i64 = i64::try_from(pagination.limit).unwrap_or(i64::MAX);
            let offset_i64 = i64::try_from(pagination.offset).unwrap_or(i64::MAX);
            let mut stmt = conn.prepare(
                "SELECT id, kind, payload_json, request_json FROM media_queue \
                 ORDER BY position ASC, id ASC LIMIT ?1 OFFSET ?2",
            )?;
            let records = stmt
                .query_map(params![limit_i64, offset_i64], parse_queue_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let items = records
                .iter()
                .map(|rec| to_unified_item(conn, rec))
                .collect::<AppResult<Vec<_>>>()?;
            Ok(pagination.response(items, total))
        })
    }
}

fn count_in_conn(conn: &Connection) -> AppResult<usize> {
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM media_queue", [], |row| row.get(0))?;
    Ok(usize::try_from(total.max(0)).unwrap_or(0))
}

fn entries_in_conn(conn: &Connection) -> AppResult<Vec<MediaQueueRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, payload_json, request_json FROM media_queue ORDER BY position ASC, id ASC",
    )?;
    let rows = stmt
        .query_map([], parse_queue_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn parse_queue_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MediaQueueRecord> {
    let id: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let payload_json: String = row.get(2)?;
    let request_json: String = row.get(3)?;
    let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
    let request: MediaQueueRequestContext =
        serde_json::from_str(&request_json).unwrap_or(MediaQueueRequestContext {
            requested_by: "admin".to_owned(),
            requested_name: None,
            source: "web".to_owned(),
            command_name: None,
            command_id: None,
        });
    Ok(MediaQueueRecord {
        id,
        kind,
        payload,
        request,
    })
}

fn to_unified_item(conn: &Connection, record: &MediaQueueRecord) -> AppResult<Value> {
    let mut item = Map::new();
    item.insert("id".to_owned(), Value::String(record.id.clone()));
    item.insert("kind".to_owned(), Value::String(record.kind.clone()));
    item.insert(
        "requestedBy".to_owned(),
        Value::String(record.request.requested_by.clone()),
    );
    if let Some(name) = &record.request.requested_name {
        item.insert("requestedName".to_owned(), Value::String(name.clone()));
    }
    item.insert(
        "source".to_owned(),
        Value::String(record.request.source.clone()),
    );

    match record.kind.as_str() {
        "video" => populate_video_item(&mut item, record),
        "music" => populate_music_item(conn, &mut item, record)?,
        _ => populate_sound_item(conn, &mut item, record)?,
    }

    Ok(Value::Object(item))
}

fn populate_video_item(item: &mut Map<String, Value>, record: &MediaQueueRecord) {
    let title = record
        .payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Vídeo")
        .to_owned();
    let provider = record
        .payload
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("local")
        .to_owned();
    #[allow(clippy::cast_possible_truncation)]
    let duration_ms = record
        .payload
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|d| *d > 0.0 && d.is_finite())
        .map(|d| (d * 1000.0).round() as i64);
    let size_bytes = record
        .payload
        .get("sizeBytes")
        .cloned()
        .unwrap_or(Value::Null);
    item.insert("title".to_owned(), Value::String(title));
    item.insert("provider".to_owned(), Value::String(provider));
    item.insert(
        "durationMs".to_owned(),
        duration_ms.map_or(Value::Null, Value::from),
    );
    item.insert("sizeBytes".to_owned(), size_bytes);
    item.insert("soundId".to_owned(), Value::from(0));
    item.insert("video".to_owned(), record.payload.clone());
}

fn populate_music_item(
    conn: &Connection,
    item: &mut Map<String, Value>,
    record: &MediaQueueRecord,
) -> AppResult<()> {
    let music_id = record
        .payload
        .get("musicId")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let track: Option<(String, String, Option<i64>)> = conn
        .query_row(
            "SELECT title, provider, duration_ms FROM music_tracks WHERE id = ?1",
            params![music_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (title, raw_provider, duration_ms) =
        track.unwrap_or_else(|| ("Áudio indisponível".to_owned(), "youtube".to_owned(), None));
    let provider = match raw_provider.as_str() {
        "youtube_music" | "spotify" => raw_provider,
        _ => "youtube".to_owned(),
    };
    item.insert("title".to_owned(), Value::String(title));
    item.insert("provider".to_owned(), Value::String(provider));
    item.insert(
        "durationMs".to_owned(),
        duration_ms.map_or(Value::Null, Value::from),
    );
    item.insert("soundId".to_owned(), Value::from(0));
    item.insert("musicId".to_owned(), Value::from(music_id));
    Ok(())
}

fn populate_sound_item(
    conn: &Connection,
    item: &mut Map<String, Value>,
    record: &MediaQueueRecord,
) -> AppResult<()> {
    let sound_id = record
        .payload
        .get("soundId")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let sound: Option<(String, Option<i64>, Option<i64>)> = conn
        .query_row(
            "SELECT name, duration_ms, size_bytes FROM sounds WHERE id = ?1",
            params![sound_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let (title, duration_ms, size_bytes) =
        sound.unwrap_or_else(|| ("Áudio indisponível".to_owned(), None, None));
    item.insert("title".to_owned(), Value::String(title));
    item.insert(
        "provider".to_owned(),
        Value::String("soundboard".to_owned()),
    );
    item.insert(
        "durationMs".to_owned(),
        duration_ms.map_or(Value::Null, Value::from),
    );
    if let Some(bytes) = size_bytes.filter(|b| *b > 0) {
        item.insert("sizeBytes".to_owned(), Value::from(bytes));
    }
    item.insert("soundId".to_owned(), Value::from(sound_id));
    Ok(())
}
