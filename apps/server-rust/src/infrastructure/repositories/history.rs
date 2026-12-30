use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value};

use crate::domain::history::{
    HistoryCategory, HistoryEntry, HistoryFilter, HistoryStatus, NewHistoryEntry, new_uuid_v7,
    now_utc_iso_ms, sanitize_history_error,
};
use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

#[derive(Debug, Clone)]
pub struct HistoryRepository {
    db: Database,
}

impl HistoryRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    /// Inserts a new record into the unified `history` table.
    ///
    /// If `queue_item_id` is present and already exists, returns the existing record's ID
    /// without duplicating the row (idempotency policy for retries/callbacks).
    pub fn record(&self, input: &NewHistoryEntry) -> AppResult<String> {
        let id = new_uuid_v7();
        let now = now_utc_iso_ms();
        let started_at = matches!(
            input.status,
            HistoryStatus::Playing
                | HistoryStatus::Completed
                | HistoryStatus::Stopped
                | HistoryStatus::Error
        )
        .then(|| now.clone());
        let completed_at = input.status.is_terminal().then(|| now.clone());
        let error_message = input
            .error_message
            .as_deref()
            .map(sanitize_history_error)
            .filter(|s| !s.is_empty());
        let metadata_json = input.metadata.to_json_string()?;
        let requested_name = match input.source {
            crate::domain::history::HistorySource::Web => Some(
                input
                    .requested_name
                    .clone()
                    .unwrap_or_else(|| "admin".to_owned()),
            ),
            _ => input
                .requested_name
                .clone()
                .or_else(|| Some(input.requested_by.clone())),
        };

        self.db.with_conn(|conn| {
            if let Some(ref qid) = input.queue_item_id
                && let Some(existing_id) = conn
                    .query_row(
                        "SELECT id FROM history WHERE queue_item_id = ?1",
                        params![qid],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
            {
                return Ok(existing_id);
            }

            conn.execute(
                "INSERT INTO history ( \
                    id, category, action, status, title, resource_id, queue_item_id, \
                    correlation_id, requested_by, requested_name, source, target_adapter, \
                    channel_id, provider, error_message, metadata_json, created_at, \
                    started_at, completed_at, updated_at \
                 ) VALUES ( \
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                    ?16, ?17, ?18, ?19, ?20 \
                 )",
                params![
                    id,
                    input.category.as_str(),
                    input.action,
                    input.status.as_str(),
                    input.title,
                    input.resource_id,
                    input.queue_item_id,
                    input.correlation_id,
                    input.requested_by,
                    requested_name,
                    input.source.as_str(),
                    input.target_adapter.as_str(),
                    input.channel_id,
                    input.provider,
                    error_message,
                    metadata_json,
                    now,
                    started_at,
                    completed_at,
                    now,
                ],
            )?;
            Ok(id)
        })
    }

    /// Transitions an existing history entry to a new lifecycle status, validating transitions.
    pub fn transition(
        &self,
        id: &str,
        next_status: HistoryStatus,
        error_message: Option<&str>,
    ) -> AppResult<()> {
        let now = now_utc_iso_ms();
        let sanitized_error = error_message
            .map(sanitize_history_error)
            .filter(|s| !s.is_empty());

        self.db.with_app_conn(|conn| {
            let current_raw: Option<String> = conn
                .query_row(
                    "SELECT status FROM history WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;

            let Some(current_raw) = current_raw else {
                return Err(AppError::not_found("Registro de histórico não encontrado"));
            };
            let current = current_raw.parse::<HistoryStatus>()?;
            if !current.can_transition_to(next_status) {
                return Err(AppError::conflict(format!(
                    "Transição de status inválida no histórico: {current} -> {next_status}"
                )));
            }

            let set_started = matches!(next_status, HistoryStatus::Playing);
            let set_completed = next_status.is_terminal();

            conn.execute(
                "UPDATE history \
                 SET status = ?1, \
                     error_message = COALESCE(?2, error_message), \
                     started_at = CASE WHEN ?3 THEN COALESCE(started_at, ?4) ELSE started_at END, \
                     completed_at = CASE WHEN ?5 THEN COALESCE(completed_at, ?4) ELSE completed_at END, \
                     updated_at = ?4 \
                 WHERE id = ?6",
                params![
                    next_status.as_str(),
                    sanitized_error,
                    i32::from(set_started),
                    now,
                    i32::from(set_completed),
                    id,
                ],
            )?;
            Ok(())
        })
    }

    /// Queries the unified `history` table with structured filters and deterministic pagination.
    pub fn paginate(
        &self,
        pagination: Pagination,
        filter: &HistoryFilter,
    ) -> AppResult<PaginatedResponse<HistoryEntry>> {
        let cat = filter.category.map(HistoryCategory::as_str);
        let status = filter.status.map(HistoryStatus::as_str);
        let target = filter
            .target_adapter
            .map(crate::domain::history::MediaTarget::as_str);

        self.db.with_read_conn(|conn| {
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM history \
                 WHERE (?1 IS NULL OR category = ?1) \
                   AND (?2 IS NULL OR action = ?2) \
                   AND (?3 IS NULL OR provider = ?3) \
                   AND (?4 IS NULL OR status = ?4) \
                   AND (?5 IS NULL OR requested_by = ?5) \
                   AND (?6 IS NULL OR correlation_id = ?6) \
                   AND (?7 IS NULL OR created_at >= ?7) \
                   AND (?8 IS NULL OR created_at <= ?8) \
                   AND (?9 IS NULL OR target_adapter = ?9)",
                params![
                    cat,
                    filter.action,
                    filter.provider,
                    status,
                    filter.requested_by,
                    filter.correlation_id,
                    filter.from,
                    filter.to,
                    target,
                ],
                |row| row.get(0),
            )?;
            let total_u64 = u64::try_from(total.max(0)).unwrap_or(0);

            let limit_i64 = i64::try_from(pagination.limit).unwrap_or(i64::MAX);
            let offset_i64 = i64::try_from(pagination.offset).unwrap_or(i64::MAX);

            let mut stmt = conn.prepare(
                "SELECT id, category, action, status, title, resource_id, queue_item_id, \
                        correlation_id, requested_by, requested_name, source, target_adapter, \
                        channel_id, provider, error_message, metadata_json, created_at, \
                        started_at, completed_at, updated_at \
                 FROM history \
                 WHERE (?1 IS NULL OR category = ?1) \
                   AND (?2 IS NULL OR action = ?2) \
                   AND (?3 IS NULL OR provider = ?3) \
                   AND (?4 IS NULL OR status = ?4) \
                   AND (?5 IS NULL OR requested_by = ?5) \
                   AND (?6 IS NULL OR correlation_id = ?6) \
                   AND (?7 IS NULL OR created_at >= ?7) \
                   AND (?8 IS NULL OR created_at <= ?8) \
                   AND (?9 IS NULL OR target_adapter = ?9) \
                 ORDER BY created_at DESC, id DESC \
                 LIMIT ?10 OFFSET ?11",
            )?;

            let entries = stmt
                .query_map(
                    params![
                        cat,
                        filter.action,
                        filter.provider,
                        status,
                        filter.requested_by,
                        filter.correlation_id,
                        filter.from,
                        filter.to,
                        target,
                        limit_i64,
                        offset_i64,
                    ],
                    map_history_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;

            Ok(pagination.response(entries, total_u64))
        })
    }

    /// Returns all entries sharing a `correlation_id`, ordered chronologically.
    pub fn by_correlation(&self, correlation_id: &str) -> AppResult<Vec<HistoryEntry>> {
        self.db.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, category, action, status, title, resource_id, queue_item_id, \
                        correlation_id, requested_by, requested_name, source, target_adapter, \
                        channel_id, provider, error_message, metadata_json, created_at, \
                        started_at, completed_at, updated_at \
                 FROM history \
                 WHERE correlation_id = ?1 \
                 ORDER BY created_at ASC, id ASC",
            )?;
            let rows = stmt
                .query_map(params![correlation_id], map_history_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Returns the most recent timestamp for a given category (e.g. `lastRecognizedAt` for voice).
    pub fn last_created_at(&self, category: HistoryCategory) -> AppResult<Option<String>> {
        self.db.with_read_conn(|conn| {
            conn.query_row(
                "SELECT created_at FROM history WHERE category = ?1 ORDER BY created_at DESC, id DESC LIMIT 1",
                params![category.as_str()],
                |row| row.get(0),
            )
            .optional()
        })
    }

    /// Deletes a history entry by ID.
    pub fn delete(&self, id: &str) -> AppResult<bool> {
        self.db.with_conn(|conn| {
            let deleted = conn.execute("DELETE FROM history WHERE id = ?1", params![id])?;
            Ok(deleted > 0)
        })
    }
}

fn map_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    let id: String = row.get(0)?;
    let category: String = row.get(1)?;
    let action: String = row.get(2)?;
    let status: String = row.get(3)?;
    let title: String = row.get(4)?;
    let resource_id: Option<String> = row.get(5)?;
    let queue_item_id: Option<String> = row.get(6)?;
    let correlation_id: Option<String> = row.get(7)?;
    let requested_by: String = row.get(8)?;
    let requested_name: Option<String> = row.get(9)?;
    let source: String = row.get(10)?;
    let target_adapter: String = row.get(11)?;
    let channel_id: Option<String> = row.get(12)?;
    let provider: Option<String> = row.get(13)?;
    let error_message: Option<String> = row.get(14)?;
    let metadata_json: String = row.get(15)?;
    let created_at: String = row.get(16)?;
    let started_at: Option<String> = row.get(17)?;
    let completed_at: Option<String> = row.get(18)?;
    let updated_at: String = row.get(19)?;

    let metadata: Value =
        serde_json::from_str(&metadata_json).unwrap_or_else(|_| Value::Object(Map::new()));
    let artist = metadata
        .get("artist")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let command_name = metadata
        .get("command_name")
        .and_then(Value::as_str)
        .map(str::to_owned);

    Ok(HistoryEntry {
        id,
        kind: category.clone(),
        category,
        action,
        status,
        title,
        resource_id,
        queue_item_id,
        correlation_id,
        requested_by,
        requested_name,
        source,
        target_adapter,
        channel_id,
        provider,
        error_message,
        metadata,
        played_at: created_at.clone(),
        created_at,
        started_at,
        completed_at,
        updated_at,
        artist,
        command_name,
    })
}
