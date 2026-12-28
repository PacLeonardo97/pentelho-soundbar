-- Per-adapter playback destination (`teamspeak`, `discord`, `web`) for unified queue and history.

ALTER TABLE media_queue
    ADD COLUMN target_adapter TEXT NOT NULL DEFAULT 'teamspeak'
    CHECK (target_adapter IN ('teamspeak', 'discord', 'web'));

CREATE INDEX IF NOT EXISTS idx_media_queue_target_position
    ON media_queue (target_adapter, position ASC, id ASC);

ALTER TABLE history
    ADD COLUMN target_adapter TEXT NOT NULL DEFAULT 'teamspeak'
    CHECK (target_adapter IN ('teamspeak', 'discord', 'web'));

CREATE INDEX IF NOT EXISTS idx_history_target_created
    ON history (target_adapter, created_at DESC);
