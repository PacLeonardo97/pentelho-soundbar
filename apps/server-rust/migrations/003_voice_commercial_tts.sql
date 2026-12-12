-- =============================================================================
-- SoundBot — Migration 003: Allow Commercial/Remote TTS Providers in voice_settings
-- Non-destructive table rebuild preserving all existing voice_settings values
-- while extending tts_provider CHECK constraint to support opt-in remote TTS.
-- =============================================================================

CREATE TABLE voice_settings_v3 (
    id                        INTEGER PRIMARY KEY CHECK (id = 1),
    enabled                   INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    language                  TEXT NOT NULL DEFAULT 'pt-BR',
    recognition_mode          TEXT NOT NULL DEFAULT 'restricted' CHECK (recognition_mode IN ('restricted', 'free')),
    wake_word                 TEXT NOT NULL DEFAULT 'Pentelho',
    wake_word_sensitivity     REAL NOT NULL DEFAULT 0.70 CHECK (wake_word_sensitivity >= 0.0 AND wake_word_sensitivity <= 1.0),
    wake_word_timeout_seconds INTEGER NOT NULL DEFAULT 6 CHECK (wake_word_timeout_seconds BETWEEN 1 AND 60),
    wake_word_provider        TEXT NOT NULL DEFAULT 'vosk' CHECK (wake_word_provider IN ('vosk')),
    wake_word_model           TEXT NOT NULL DEFAULT 'vosk-model-small-pt-0.3',
    stt_provider              TEXT NOT NULL DEFAULT 'vosk' CHECK (stt_provider IN ('vosk', 'whisper')),
    stt_model                 TEXT NOT NULL DEFAULT 'vosk-model-small-pt-0.3',
    whisper_threads           INTEGER NOT NULL DEFAULT 2 CHECK (whisper_threads BETWEEN 1 AND 8),
    tts_enabled               INTEGER NOT NULL DEFAULT 0 CHECK (tts_enabled IN (0, 1)),
    tts_provider              TEXT NOT NULL DEFAULT 'piper'
        CHECK (tts_provider IN ('piper', 'espeak-ng', 'elevenlabs', 'azure_speech', 'amazon_polly', 'custom_remote_tts')),
    tts_model                 TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_voice                 TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_speed                 REAL NOT NULL DEFAULT 1.0 CHECK (tts_speed >= 0.25 AND tts_speed <= 4.0),
    tts_volume                INTEGER NOT NULL DEFAULT 80 CHECK (tts_volume BETWEEN 0 AND 100),
    unrecognized_response_tts TEXT NOT NULL DEFAULT 'não entendi',
    updated_at                TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    vad_provider              TEXT NOT NULL DEFAULT 'earshot',
    activation_policy         TEXT NOT NULL DEFAULT 'isolated'
        CHECK (activation_policy IN ('isolated', 'single_phrase')),
    tts_fallback_enabled      INTEGER NOT NULL DEFAULT 1
        CHECK (tts_fallback_enabled IN (0, 1)),
    max_concurrent_sessions   INTEGER NOT NULL DEFAULT 4
        CHECK (max_concurrent_sessions >= 1 AND max_concurrent_sessions <= 32)
);

INSERT INTO voice_settings_v3 (
    id, enabled, language, recognition_mode, wake_word, wake_word_sensitivity,
    wake_word_timeout_seconds, wake_word_provider, wake_word_model,
    stt_provider, stt_model, whisper_threads,
    tts_enabled, tts_provider, tts_model, tts_voice, tts_speed, tts_volume,
    unrecognized_response_tts, updated_at,
    vad_provider, activation_policy, tts_fallback_enabled, max_concurrent_sessions
)
SELECT
    id, enabled, language, recognition_mode, wake_word, wake_word_sensitivity,
    wake_word_timeout_seconds, wake_word_provider, wake_word_model,
    stt_provider, stt_model, whisper_threads,
    tts_enabled, tts_provider, tts_model, tts_voice, tts_speed, tts_volume,
    unrecognized_response_tts, updated_at,
    vad_provider, activation_policy, tts_fallback_enabled, max_concurrent_sessions
FROM voice_settings;

DROP TABLE voice_settings;
ALTER TABLE voice_settings_v3 RENAME TO voice_settings;
