-- Voice Triggers persistence: settings (disabled by default), triggers, and privacy-safe execution metadata history.

CREATE TABLE IF NOT EXISTS voice_settings (
    id INTEGER PRIMARY KEY CHECK(id = 1),
    enabled INTEGER NOT NULL DEFAULT 0,
    language TEXT NOT NULL DEFAULT 'pt-BR',
    recognition_mode TEXT NOT NULL DEFAULT 'restricted' CHECK(recognition_mode IN ('restricted', 'free')),
    wake_word TEXT NOT NULL DEFAULT 'Pentelho',
    wake_word_sensitivity REAL NOT NULL DEFAULT 0.70,
    wake_word_timeout_seconds INTEGER NOT NULL DEFAULT 6,
    stt_provider TEXT NOT NULL DEFAULT 'vosk',
    stt_model TEXT NOT NULL DEFAULT 'vosk-model-small-pt-0.3',
    tts_enabled INTEGER NOT NULL DEFAULT 0,
    tts_provider TEXT NOT NULL DEFAULT 'piper',
    tts_model TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_voice TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_speed REAL NOT NULL DEFAULT 1.0,
    tts_volume INTEGER NOT NULL DEFAULT 80,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

INSERT OR IGNORE INTO voice_settings (id) VALUES (1);

CREATE TABLE IF NOT EXISTS voice_triggers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    phrases_json TEXT NOT NULL,
    match_type TEXT NOT NULL CHECK(match_type IN ('exact', 'contains', 'pattern')),
    action TEXT NOT NULL,
    parameters_json TEXT NOT NULL DEFAULT '{}',
    priority INTEGER NOT NULL DEFAULT 100,
    cooldown_seconds INTEGER NOT NULL DEFAULT 5,
    min_confidence REAL NOT NULL DEFAULT 0.75,
    require_wake_word INTEGER NOT NULL DEFAULT 1,
    permissions_json TEXT NOT NULL DEFAULT '[]',
    response_tts TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_voice_triggers_priority
    ON voice_triggers (priority DESC, name ASC);

-- Stores ONLY execution metadata and matched trigger phrase template (or short ignore reason).
-- Never stores raw audio or full conversations.
CREATE TABLE IF NOT EXISTS voice_trigger_history (
    id TEXT PRIMARY KEY,
    trigger_id TEXT,
    trigger_name TEXT NOT NULL,
    phrase_matched TEXT NOT NULL,
    action TEXT,
    status TEXT NOT NULL CHECK(status IN ('simulated', 'completed', 'error', 'ignored')),
    confidence REAL NOT NULL DEFAULT 0.0,
    latency_ms INTEGER NOT NULL DEFAULT 0,
    executed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    error TEXT
);

CREATE INDEX IF NOT EXISTS idx_voice_trigger_history_executed_at
    ON voice_trigger_history (executed_at DESC, id DESC);
