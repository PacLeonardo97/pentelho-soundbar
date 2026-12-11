-- =============================================================================
-- SoundBot — Migration 002: Modular Voice Engine Settings & Provider Configs
-- Strictly additive, non-destructive incremental migration preserving all
-- existing voice triggers, Piper TTS settings, models, and unified history.
-- =============================================================================

ALTER TABLE voice_settings
    ADD COLUMN vad_provider TEXT NOT NULL DEFAULT 'earshot';

ALTER TABLE voice_settings
    ADD COLUMN activation_policy TEXT NOT NULL DEFAULT 'isolated'
        CHECK(activation_policy IN ('isolated', 'single_phrase'));

ALTER TABLE voice_settings
    ADD COLUMN tts_fallback_enabled INTEGER NOT NULL DEFAULT 1
        CHECK(tts_fallback_enabled IN (0, 1));

ALTER TABLE voice_settings
    ADD COLUMN max_concurrent_sessions INTEGER NOT NULL DEFAULT 4
        CHECK(max_concurrent_sessions >= 1 AND max_concurrent_sessions <= 32);

CREATE TABLE IF NOT EXISTS voice_provider_configs (
    category TEXT NOT NULL CHECK(category IN ('vad', 'kws', 'stt', 'tts')),
    provider_id TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0, 1)),
    config_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(config_json)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (category, provider_id)
);
