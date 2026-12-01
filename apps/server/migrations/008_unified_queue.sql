CREATE TABLE IF NOT EXISTS media_queue (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('sound', 'music', 'video')),
  position INTEGER NOT NULL,
  payload_json TEXT NOT NULL CHECK(json_valid(payload_json)),
  request_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(request_json)),
  created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX IF NOT EXISTS idx_media_queue_position ON media_queue(position, id);

INSERT OR IGNORE INTO media_queue(id, kind, position, payload_json, request_json, created_at)
SELECT id, 'video', position, video_json, request_json, created_at
FROM video_queue;

DROP TABLE IF EXISTS video_queue;
