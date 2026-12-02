CREATE TABLE torrent_sources (
 id TEXT PRIMARY KEY,
 info_hash TEXT NOT NULL,
 file_index INTEGER NOT NULL,
 magnet TEXT NOT NULL,
 file_path TEXT NOT NULL,
 file_size INTEGER NOT NULL,
 title TEXT NOT NULL,
 description TEXT NOT NULL DEFAULT '',
 created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

DROP TRIGGER IF EXISTS history_video_update;
CREATE TRIGGER history_video_update AFTER UPDATE ON video_history BEGIN
 UPDATE history_entries SET status=NEW.status,error_message=NEW.error,
 metadata_json=json_object('video',json(NEW.video_json),'command_name',NEW.command_name),
 requested_name=CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END
 WHERE reference='video:'||NEW.id;
END;
