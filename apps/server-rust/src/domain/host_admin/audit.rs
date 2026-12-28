//! SQLite persistence for Host Administration audit log and `TeamSpeak` Discord panel state.

use rusqlite::params;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::AppResult;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostAdminAuditEntry {
    pub id: i64,
    pub request_id: String,
    pub source: String,
    pub actor: String,
    pub guild_id: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub outcome: String,
    pub detail: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct AuditRecordInput<'a> {
    pub request_id: &'a str,
    pub source: &'a str,
    pub actor: &'a str,
    pub guild_id: Option<&'a str>,
    pub action: &'a str,
    pub target: Option<&'a str>,
    pub outcome: &'a str,
    pub detail: Option<&'a str>,
}

pub fn record_audit(db: &Database, entry: &AuditRecordInput<'_>) -> AppResult<()> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO host_admin_audit_log
             (request_id, source, actor, guild_id, action, target, outcome, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                entry.request_id,
                entry.source,
                entry.actor,
                entry.guild_id,
                entry.action,
                entry.target,
                entry.outcome,
                entry.detail,
            ],
        )?;
        Ok(())
    })
}

pub fn list_recent_audit(db: &Database, limit: u32) -> AppResult<Vec<HostAdminAuditEntry>> {
    let capped = i64::from(limit.clamp(1, 100));
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, request_id, source, actor, guild_id, action, target, outcome, detail, created_at
             FROM host_admin_audit_log
             ORDER BY created_at DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([capped], |row| {
                Ok(HostAdminAuditEntry {
                    id: row.get(0)?,
                    request_id: row.get(1)?,
                    source: row.get(2)?,
                    actor: row.get(3)?,
                    guild_id: row.get(4)?,
                    action: row.get(5)?,
                    target: row.get(6)?,
                    outcome: row.get(7)?,
                    detail: row.get(8)?,
                    created_at: row.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

#[derive(Debug, Clone)]
pub struct PersistedPanelMessage {
    pub channel_id: String,
    pub message_id: String,
    pub bot_user_id: String,
}

pub fn load_panel_message(
    db: &Database,
    channel_id: &str,
) -> AppResult<Option<PersistedPanelMessage>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT channel_id, message_id, bot_user_id
             FROM teamspeak_panel_state
             WHERE channel_id = ?1",
        )?;
        let mut rows = stmt.query([channel_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(PersistedPanelMessage {
                channel_id: row.get(0)?,
                message_id: row.get(1)?,
                bot_user_id: row.get(2)?,
            }))
        } else {
            Ok(None)
        }
    })
}

pub fn save_panel_message(
    db: &Database,
    channel_id: &str,
    message_id: &str,
    bot_user_id: &str,
) -> AppResult<()> {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO teamspeak_panel_state (channel_id, message_id, bot_user_id, updated_at)
             VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT(channel_id) DO UPDATE SET
               message_id = excluded.message_id,
               bot_user_id = excluded.bot_user_id,
               updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![channel_id, message_id, bot_user_id],
        )?;
        Ok(())
    })
}
