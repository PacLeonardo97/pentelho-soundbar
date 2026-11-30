ALTER TABLE music_history ADD COLUMN queue_item_id TEXT;
ALTER TABLE music_history ADD COLUMN source TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE music_history ADD COLUMN requested_name TEXT;
ALTER TABLE music_history ADD COLUMN command_name TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS idx_music_history_queue_item ON music_history(queue_item_id);
