-- Per-adapter volume overrides for individual sounds and global sound/music/video outputs.

CREATE TABLE IF NOT EXISTS sound_adapter_volumes (
    sound_id       INTEGER NOT NULL REFERENCES sounds(id) ON DELETE CASCADE,
    target_adapter TEXT NOT NULL CHECK (target_adapter IN ('teamspeak', 'discord', 'web')),
    volume         INTEGER NOT NULL CHECK (volume BETWEEN 0 AND 100),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (sound_id, target_adapter)
);

CREATE TABLE IF NOT EXISTS adapter_volumes (
    media_kind     TEXT NOT NULL CHECK (media_kind IN ('sound', 'music', 'video')),
    target_adapter TEXT NOT NULL CHECK (target_adapter IN ('teamspeak', 'discord', 'web')),
    volume         INTEGER NOT NULL CHECK (volume BETWEEN 0 AND 100),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (media_kind, target_adapter)
);
