-- Migration 008: Host Administration audit trail and TeamSpeak Discord panel persistence.

CREATE TABLE IF NOT EXISTS host_admin_audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id TEXT NOT NULL,
    source TEXT NOT NULL,
    actor TEXT NOT NULL,
    guild_id TEXT,
    action TEXT NOT NULL,
    target TEXT,
    outcome TEXT NOT NULL,
    detail TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_host_admin_audit_created
    ON host_admin_audit_log (created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS teamspeak_panel_state (
    channel_id TEXT PRIMARY KEY,
    message_id TEXT NOT NULL,
    bot_user_id TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
