-- SoundBot Definitive Database Baseline (v2-unified-baseline)
-- Clean, consolidated schema: single unified `history` table (no sync triggers),
-- enriched `media_queue`, standardized UTC ISO-8601 millisecond timestamps,
-- explicit unit suffixes (`duration_ms`, `size_bytes`), boolean/enum/JSON constraints,
-- and complete Voice Triggers + Whisper multilingual defaults.

-- ============================================================================
-- 1. System and Configuration
-- ============================================================================

CREATE TABLE IF NOT EXISTS schema_migrations (
    version     INTEGER PRIMARY KEY,
    baseline_id TEXT NOT NULL,
    checksum    TEXT NOT NULL,
    applied_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS settings (
    id         INTEGER PRIMARY KEY,
    key        TEXT NOT NULL UNIQUE,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 2. Authentication and Users
-- ============================================================================

CREATE TABLE IF NOT EXISTS users (
    id            INTEGER PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('admin', 'moderator', 'user')),
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 3. Media Libraries
-- ============================================================================

CREATE TABLE IF NOT EXISTS sounds (
    id                INTEGER PRIMARY KEY,
    name              TEXT NOT NULL,
    original_filename TEXT NOT NULL,
    stored_filename   TEXT NOT NULL UNIQUE,
    file_path         TEXT NOT NULL UNIQUE,
    mime_type         TEXT NOT NULL,
    size_bytes        INTEGER NOT NULL CHECK (size_bytes >= 0),
    duration_ms       INTEGER NOT NULL CHECK (duration_ms >= 0),
    volume            INTEGER NOT NULL DEFAULT 50 CHECK (volume BETWEEN 0 AND 100),
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS music_tracks (
    id          INTEGER PRIMARY KEY,
    provider    TEXT NOT NULL CHECK (provider IN ('youtube', 'youtube_music', 'spotify', 'local')),
    provider_id TEXT NOT NULL,
    title       TEXT NOT NULL,
    artist      TEXT NOT NULL,
    album       TEXT,
    duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
    thumbnail   TEXT,
    url         TEXT NOT NULL,
    playable    INTEGER NOT NULL DEFAULT 0 CHECK (playable IN (0, 1)),
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (provider, provider_id)
);

CREATE TABLE IF NOT EXISTS videos (
    id              TEXT PRIMARY KEY,
    title           TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    stored_filename TEXT NOT NULL UNIQUE,
    mime_type       TEXT NOT NULL,
    duration_ms     INTEGER NOT NULL CHECK (duration_ms >= 0),
    width           INTEGER NOT NULL CHECK (width >= 0),
    height          INTEGER NOT NULL CHECK (height >= 0),
    fps             REAL NOT NULL CHECK (fps >= 0),
    size_bytes      INTEGER NOT NULL CHECK (size_bytes >= 0),
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS torrent_sources (
    id          TEXT PRIMARY KEY,
    info_hash   TEXT NOT NULL,
    file_index  INTEGER NOT NULL CHECK (file_index >= -1),
    magnet      TEXT NOT NULL,
    file_path   TEXT NOT NULL,
    size_bytes  INTEGER NOT NULL CHECK (size_bytes >= 0),
    title       TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 4. Music Collections
-- ============================================================================

CREATE TABLE IF NOT EXISTS music_playlists (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS music_playlist_tracks (
    playlist_id INTEGER NOT NULL REFERENCES music_playlists(id) ON DELETE CASCADE,
    track_id    INTEGER NOT NULL REFERENCES music_tracks(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL CHECK (position >= 0),
    PRIMARY KEY (playlist_id, position)
);

CREATE TABLE IF NOT EXISTS music_favorites (
    track_id   INTEGER PRIMARY KEY REFERENCES music_tracks(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 5. Commands and Triggers
-- ============================================================================

CREATE TABLE IF NOT EXISTS commands (
    id               INTEGER PRIMARY KEY,
    name             TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    trigger          TEXT NOT NULL UNIQUE,
    sound_id         INTEGER NOT NULL REFERENCES sounds(id) ON DELETE RESTRICT,
    enabled          INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    cooldown_seconds INTEGER NOT NULL DEFAULT 0 CHECK (cooldown_seconds >= 0),
    permission       TEXT NOT NULL DEFAULT 'everyone',
    created_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS event_triggers (
    id         INTEGER PRIMARY KEY,
    event_type TEXT NOT NULL,
    target_uid TEXT,
    channel_id TEXT,
    sound_id   INTEGER NOT NULL REFERENCES sounds(id) ON DELETE RESTRICT,
    enabled    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS voice_triggers (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL,
    description       TEXT NOT NULL DEFAULT '',
    phrases_json      TEXT NOT NULL CHECK (json_valid(phrases_json) AND json_type(phrases_json) = 'array'),
    match_type        TEXT NOT NULL CHECK (match_type IN ('exact', 'contains', 'pattern')),
    action            TEXT NOT NULL,
    parameters_json   TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(parameters_json) AND json_type(parameters_json) = 'object'),
    priority          INTEGER NOT NULL DEFAULT 100,
    cooldown_seconds  INTEGER NOT NULL DEFAULT 5 CHECK (cooldown_seconds >= 0),
    min_confidence    REAL NOT NULL DEFAULT 0.75 CHECK (min_confidence >= 0.0 AND min_confidence <= 1.0),
    require_wake_word INTEGER NOT NULL DEFAULT 1 CHECK (require_wake_word IN (0, 1)),
    permissions_json  TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(permissions_json) AND json_type(permissions_json) = 'array'),
    response_tts      TEXT NOT NULL DEFAULT '',
    enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 6. Voice Configuration (Singleton)
-- ============================================================================

CREATE TABLE IF NOT EXISTS voice_settings (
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
    tts_provider              TEXT NOT NULL DEFAULT 'piper' CHECK (tts_provider IN ('piper', 'espeak-ng')),
    tts_model                 TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_voice                 TEXT NOT NULL DEFAULT 'pt_BR-faber-medium',
    tts_speed                 REAL NOT NULL DEFAULT 1.0 CHECK (tts_speed >= 0.25 AND tts_speed <= 4.0),
    tts_volume                INTEGER NOT NULL DEFAULT 80 CHECK (tts_volume BETWEEN 0 AND 100),
    unrecognized_response_tts TEXT NOT NULL DEFAULT 'não entendi',
    updated_at                TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 7. Unified Media Queue
-- ============================================================================

CREATE TABLE IF NOT EXISTS media_queue (
    id             TEXT PRIMARY KEY,
    kind           TEXT NOT NULL CHECK (kind IN ('sound', 'music', 'video')),
    position       INTEGER NOT NULL,
    resource_id    TEXT,
    provider       TEXT,
    requested_by   TEXT NOT NULL,
    requested_name TEXT,
    source         TEXT NOT NULL CHECK (source IN ('teamspeak', 'web', 'api', 'event', 'voice', 'system')),
    channel_id     TEXT,
    correlation_id TEXT,
    payload_json   TEXT NOT NULL CHECK (json_valid(payload_json) AND json_type(payload_json) = 'object'),
    metadata_json  TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json) AND json_type(metadata_json) = 'object'),
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 8. Unified Execution History (Single Source of Truth)
-- ============================================================================

CREATE TABLE IF NOT EXISTS history (
    id             TEXT PRIMARY KEY,
    category       TEXT NOT NULL CHECK (category IN ('sound', 'music', 'video', 'voice', 'tts', 'bot')),
    action         TEXT NOT NULL,
    status         TEXT NOT NULL CHECK (status IN ('pending', 'playing', 'completed', 'stopped', 'cancelled', 'interrupted', 'error', 'ignored', 'simulated')),
    title          TEXT NOT NULL,
    resource_id    TEXT,
    queue_item_id  TEXT,
    correlation_id TEXT,
    requested_by   TEXT NOT NULL,
    requested_name TEXT,
    source         TEXT NOT NULL CHECK (source IN ('teamspeak', 'web', 'api', 'event', 'voice', 'system')),
    channel_id     TEXT,
    provider       TEXT,
    error_message  TEXT,
    metadata_json  TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json) AND json_type(metadata_json) = 'object'),
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    started_at     TEXT,
    completed_at   TEXT,
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- ============================================================================
-- 9. Infrastructure Persistence
-- ============================================================================

CREATE TABLE IF NOT EXISTS dht_nodes (
    host             TEXT NOT NULL,
    port             INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
    source           TEXT NOT NULL DEFAULT 'dht',
    first_seen_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_seen_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    last_restored_at TEXT,
    success_count    INTEGER NOT NULL DEFAULT 1 CHECK (success_count >= 0),
    failure_count    INTEGER NOT NULL DEFAULT 0 CHECK (failure_count >= 0),
    PRIMARY KEY (host, port)
);

CREATE TABLE IF NOT EXISTS hardware_capabilities (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    category       TEXT NOT NULL,
    capability_key TEXT NOT NULL UNIQUE,
    value_json     TEXT NOT NULL CHECK (json_valid(value_json)),
    status         TEXT NOT NULL CHECK (status IN ('available', 'unavailable', 'unsupported', 'unknown', 'error')),
    source         TEXT NOT NULL,
    metadata_json  TEXT CHECK (metadata_json IS NULL OR json_valid(metadata_json)),
    detected_at    TEXT NOT NULL,
    updated_at     TEXT NOT NULL,
    schema_version INTEGER NOT NULL DEFAULT 1
);

-- ============================================================================
-- 10. Indexes
-- ============================================================================

CREATE INDEX IF NOT EXISTS idx_commands_sound
    ON commands (sound_id);

CREATE INDEX IF NOT EXISTS idx_events_sound
    ON event_triggers (sound_id);

CREATE INDEX IF NOT EXISTS idx_videos_title
    ON videos (title COLLATE NOCASE);

CREATE INDEX IF NOT EXISTS idx_voice_triggers_priority
    ON voice_triggers (priority DESC, name ASC);

CREATE INDEX IF NOT EXISTS idx_media_queue_position
    ON media_queue (position ASC, id ASC);

CREATE INDEX IF NOT EXISTS idx_media_queue_kind_position
    ON media_queue (kind, position ASC, id ASC);

CREATE INDEX IF NOT EXISTS idx_history_created_at
    ON history (created_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_history_category_created
    ON history (category, created_at DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_history_status_playing
    ON history (status) WHERE status = 'playing';

CREATE INDEX IF NOT EXISTS idx_history_correlation
    ON history (correlation_id) WHERE correlation_id IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_history_queue_item
    ON history (queue_item_id) WHERE queue_item_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_dht_nodes_freshness
    ON dht_nodes (last_seen_at DESC, success_count DESC);

CREATE INDEX IF NOT EXISTS idx_hardware_capabilities_category
    ON hardware_capabilities (category);

CREATE INDEX IF NOT EXISTS idx_hardware_capabilities_status
    ON hardware_capabilities (status);

-- ============================================================================
-- 11. Default Settings
-- ============================================================================

INSERT OR IGNORE INTO voice_settings (id) VALUES (1);

-- ============================================================================
-- 12. Default Voice Trigger Seeds (All 11 Actions + Dynamic TTS Templates)
-- ============================================================================

INSERT OR IGNORE INTO voice_triggers (
    id, name, description, phrases_json, match_type, action, parameters_json,
    priority, cooldown_seconds, min_confidence, require_wake_word, permissions_json,
    response_tts, enabled
) VALUES
(
    'seed-voice-music-play',
    'Tocar música',
    'Pesquisa e coloca uma música da biblioteca na fila.',
    '["toca a música {query}","tocar música {query}","pesquisa {query}"]',
    'pattern',
    'music.play',
    '{"query":"{query}"}',
    50, 3, 0.75, 1, '["todos"]',
    'Tocando no {provider} a música {query}.',
    1
),
(
    'seed-voice-music-pause',
    'Pausar música',
    'Pausa a reprodução de áudio atual no TeamSpeak.',
    '["pausa a música","pausar música","pausar"]',
    'contains',
    'music.pause',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Pausando a música.',
    1
),
(
    'seed-voice-music-resume',
    'Retomar música',
    'Retoma a reprodução de áudio pausada.',
    '["continua a música","retoma a música","retomar"]',
    'contains',
    'music.resume',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Retomando a reprodução.',
    1
),
(
    'seed-voice-music-skip',
    'Pular música',
    'Avança para o próximo item da fila de reprodução.',
    '["pula a música","próxima música","pular"]',
    'contains',
    'music.skip',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Pulando para a próxima música.',
    1
),
(
    'seed-voice-playback-stop',
    'Parar reprodução',
    'Interrompe imediatamente a reprodução atual de áudio.',
    '["para tudo","parar reprodução","cala a boca"]',
    'contains',
    'playback.stop',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Parando a reprodução.',
    1
),
(
    'seed-voice-playback-volume',
    'Ajustar volume',
    'Altera o volume do soundboard/player (0 a 100%).',
    '["volume {volume}","coloca o volume em {volume}","muda o volume para {volume}"]',
    'pattern',
    'playback.volume',
    '{"volume":50}',
    50, 2, 0.75, 1, '["todos"]',
    'Ajustando o volume para {volume} por cento.',
    1
),
(
    'seed-voice-video-play',
    'Tocar vídeo',
    'Localiza um vídeo cadastrado na biblioteca pelo nome.',
    '["abre o vídeo {query}","toca o vídeo {query}"]',
    'pattern',
    'video.play',
    '{"query":"{query}"}',
    50, 3, 0.75, 1, '["todos"]',
    'Reproduzindo o vídeo {query}.',
    1
),
(
    'seed-voice-video-stop',
    'Parar vídeo',
    'Interrompe a transmissão de vídeo atual.',
    '["para o vídeo","fecha o vídeo","parar vídeo"]',
    'contains',
    'video.stop',
    '{}',
    50, 2, 0.75, 1, '["todos"]',
    'Parando a reprodução do vídeo.',
    1
),
(
    'seed-voice-tts-speak',
    'Falar texto (TTS)',
    'Lê em voz alta uma frase usando o TTS local offline.',
    '["fala {text}","diz {text}"]',
    'pattern',
    'tts.speak',
    '{"text":"{text}"}',
    50, 3, 0.75, 1, '["todos"]',
    'Claro, vou falar.',
    1
),
(
    'seed-voice-sound-play',
    'Tocar som do Soundboard (exemplo)',
    'Exemplo para disparar um efeito do Soundboard. Selecione o som e habilite.',
    '["toca a buzina","toca o efeito"]',
    'exact',
    'sound.play',
    '{"soundId":1}',
    50, 5, 0.75, 1, '["todos"]',
    'Reproduzindo o som {soundName}.',
    0
),
(
    'seed-voice-bot-move',
    'Mover bot para canal (exemplo)',
    'Exemplo para mover o bot para um canal do TeamSpeak. Escolha o canal e habilite.',
    '["vem para cá","mover bot"]',
    'contains',
    'bot.move',
    '{"channelId":"1"}',
    50, 5, 0.75, 1, '["admin"]',
    'Movendo para o canal {channelName}.',
    0
);
