use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};

use crate::infrastructure::db::Database;
use crate::shared::error::AppResult;
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Clone)]
pub struct HistoryRecord {
    pub category: String,
    pub reference: Option<String>,
    pub title: String,
    pub requested_by: String,
    pub requested_name: Option<String>,
    pub source: String,
    pub status: String,
    pub error: Option<String>,
    pub metadata: Value,
}

#[derive(Debug, Clone)]
pub struct HistoryRepository {
    db: Database,
}

impl HistoryRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn record(&self, input: &HistoryRecord) -> AppResult<i64> {
        let metadata_json = serde_json::to_string(&input.metadata)?;
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO history_entries \
                 (category, reference, title, requested_by, requested_name, source, status, error_message, metadata_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    input.category,
                    input.reference,
                    input.title,
                    input.requested_by,
                    input.requested_name,
                    input.source,
                    input.status,
                    input.error,
                    metadata_json,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        })
    }

    pub fn update(&self, id: i64, status: &str, error: Option<&str>) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE history_entries SET status = ?1, error_message = ?2 WHERE id = ?3",
                params![status, error, id],
            )?;
            Ok(())
        })
    }

    pub fn paginate(
        &self,
        pagination: Pagination,
        kind: Option<&str>,
    ) -> AppResult<PaginatedResponse<Value>> {
        self.db.with_conn(|conn| {
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM history_entries WHERE (?1 IS NULL OR category = ?1)",
                params![kind],
                |row| row.get(0),
            )?;
            let total_u64 = u64::try_from(total.max(0)).unwrap_or(0);

            let mut stmt = conn.prepare(
                "SELECT id, category, legacy_id, title, requested_by, requested_name, source, \
                 status, error_message, played_at, metadata_json \
                 FROM history_entries \
                 WHERE (?1 IS NULL OR category = ?1) \
                 ORDER BY played_at DESC, COALESCE(legacy_id, id) DESC, category ASC, id DESC \
                 LIMIT ?2 OFFSET ?3",
            )?;

            let limit_i64 = i64::try_from(pagination.limit).unwrap_or(i64::MAX);
            let offset_i64 = i64::try_from(pagination.offset).unwrap_or(i64::MAX);

            let raw_rows = stmt
                .query_map(params![kind, limit_i64, offset_i64], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, String>(10)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut data = Vec::with_capacity(raw_rows.len());
            for (
                entry_id,
                category,
                legacy_id,
                title,
                requested_by,
                requested_name,
                source,
                status,
                error_message,
                played_at,
                metadata_json,
            ) in raw_rows
            {
                let parsed: Value =
                    serde_json::from_str(&metadata_json).unwrap_or(Value::Object(Map::new()));
                let metadata = enrich_metadata(conn, &category, parsed);

                let mut item = Map::new();
                item.insert("sound_id".to_owned(), Value::Null);
                item.insert("track_id".to_owned(), Value::Null);
                item.insert("sound_name".to_owned(), Value::Null);
                if let Some(meta_obj) = metadata.as_object() {
                    for (k, v) in meta_obj {
                        item.insert(k.clone(), v.clone());
                    }
                }
                let artist = metadata
                    .get("artist")
                    .and_then(Value::as_str)
                    .map_or(Value::Null, |s| Value::String(s.to_owned()));
                let command_name = metadata
                    .get("command_name")
                    .and_then(Value::as_str)
                    .map_or(Value::Null, |s| Value::String(s.to_owned()));

                item.insert("entry_id".to_owned(), Value::from(entry_id));
                item.insert("id".to_owned(), Value::from(legacy_id.unwrap_or(entry_id)));
                item.insert("kind".to_owned(), Value::String(category));
                item.insert("title".to_owned(), Value::String(title));
                item.insert("requested_by".to_owned(), Value::String(requested_by));
                item.insert(
                    "requested_name".to_owned(),
                    requested_name.map_or(Value::Null, Value::String),
                );
                item.insert("source".to_owned(), Value::String(source));
                item.insert("status".to_owned(), Value::String(status));
                item.insert(
                    "error_message".to_owned(),
                    error_message.map_or(Value::Null, Value::String),
                );
                item.insert("played_at".to_owned(), Value::String(played_at));
                item.insert("metadata".to_owned(), metadata);
                item.insert("artist".to_owned(), artist);
                item.insert("command_name".to_owned(), command_name);

                data.push(Value::Object(item));
            }

            Ok(pagination.response(data, total_u64))
        })
    }
}

fn enrich_metadata(conn: &Connection, category: &str, mut metadata: Value) -> Value {
    if category == "video"
        && let Some(video) = metadata.get_mut("video").and_then(Value::as_object_mut)
        && video.get("provider").and_then(Value::as_str) == Some("torrent")
        && video.get("sourceUrl").and_then(Value::as_str).is_none()
    {
        let magnet = video
            .get("id")
            .and_then(Value::as_str)
            .and_then(|video_id| {
                conn.query_row(
                    "SELECT magnet FROM torrent_sources WHERE id = ?1",
                    params![video_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            })
            .or_else(|| {
                video
                    .get("torrent")
                    .and_then(|t| t.get("infoHash"))
                    .and_then(Value::as_str)
                    .map(|hash| format!("magnet:?xt=urn:btih:{hash}"))
            });

        if let Some(source_url) = magnet {
            video.insert("sourceUrl".to_owned(), Value::String(source_url));
        }
    }

    if category == "music"
        && metadata.get("source_url").and_then(Value::as_str).is_none()
        && let Some(track_id) = metadata.get("track_id").and_then(Value::as_i64)
        && let Ok(Some(url)) = conn
            .query_row(
                "SELECT url FROM music_tracks WHERE id = ?1",
                params![track_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
        && let Some(obj) = metadata.as_object_mut()
    {
        obj.insert("source_url".to_owned(), Value::String(url));
    }

    metadata
}
