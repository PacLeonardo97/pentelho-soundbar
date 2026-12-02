CREATE TABLE IF NOT EXISTS video_queue (
 id TEXT PRIMARY KEY,
 video_json TEXT NOT NULL,
 position INTEGER NOT NULL,
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_video_queue_position ON video_queue(position,id);
CREATE TABLE IF NOT EXISTS video_history (
 id TEXT PRIMARY KEY,
 video_json TEXT NOT NULL,
 played_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
 status TEXT NOT NULL CHECK(status IN ('playing','completed','stopped','error')),
 requested_by TEXT NOT NULL,
 error TEXT
);
CREATE INDEX IF NOT EXISTS idx_video_history_played ON video_history(played_at DESC,id DESC);
