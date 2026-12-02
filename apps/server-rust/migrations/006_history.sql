ALTER TABLE playback_history ADD COLUMN requested_name TEXT;
ALTER TABLE playback_history ADD COLUMN queue_item_id TEXT;
CREATE UNIQUE INDEX idx_sound_history_queue ON playback_history(queue_item_id) WHERE queue_item_id IS NOT NULL;
ALTER TABLE video_history ADD COLUMN requested_name TEXT;
ALTER TABLE video_history ADD COLUMN source TEXT NOT NULL DEFAULT 'web';
ALTER TABLE video_history ADD COLUMN command_name TEXT;
ALTER TABLE video_queue ADD COLUMN request_json TEXT NOT NULL DEFAULT '{}';
CREATE TABLE history_entries (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 category TEXT NOT NULL,
 reference TEXT UNIQUE,
 legacy_id INTEGER,
 title TEXT NOT NULL,
 requested_by TEXT NOT NULL,
 requested_name TEXT,
 source TEXT NOT NULL,
 status TEXT NOT NULL,
 error_message TEXT,
 played_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f','now')),
 metadata_json TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(metadata_json))
);
CREATE INDEX idx_history_date ON history_entries(played_at DESC,legacy_id DESC,category ASC,id DESC);
CREATE INDEX idx_history_category ON history_entries(category,played_at DESC);
CREATE TRIGGER history_sound_insert AFTER INSERT ON playback_history BEGIN INSERT INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) VALUES ('sound','sound:'||NEW.id,NEW.id,COALESCE((SELECT name FROM sounds WHERE id=NEW.sound_id),'Som removido'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error_message,NEW.played_at,json_object('sound_id',NEW.sound_id,'command_id',NEW.command_id,'channel_id',NEW.channel_id,'queue_item_id',NEW.queue_item_id,'sound_name',(SELECT name FROM sounds WHERE id=NEW.sound_id),'command_name',(SELECT trigger FROM commands WHERE id=NEW.command_id))); END;
CREATE TRIGGER history_sound_update AFTER UPDATE ON playback_history BEGIN UPDATE history_entries SET status=NEW.status,error_message=NEW.error_message,metadata_json=json_set(metadata_json,'$.channel_id',NEW.channel_id),requested_name=CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END WHERE reference='sound:'||NEW.id; END;
INSERT OR IGNORE INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) SELECT 'sound','sound:'||NEW.id,NEW.id,COALESCE((SELECT name FROM sounds WHERE id=NEW.sound_id),'Som removido'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error_message,NEW.played_at,json_object('sound_id',NEW.sound_id,'command_id',NEW.command_id,'channel_id',NEW.channel_id,'queue_item_id',NEW.queue_item_id,'sound_name',(SELECT name FROM sounds WHERE id=NEW.sound_id),'command_name',(SELECT trigger FROM commands WHERE id=NEW.command_id)) FROM playback_history AS NEW;
CREATE TRIGGER history_music_insert AFTER INSERT ON music_history BEGIN INSERT INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) VALUES ('music','music:'||NEW.id,NEW.id,COALESCE((SELECT title FROM music_tracks WHERE id=NEW.track_id),'Música removida'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error_message,NEW.played_at,json_object('track_id',NEW.track_id,'artist',(SELECT artist FROM music_tracks WHERE id=NEW.track_id),'command_name',NEW.command_name,'queue_item_id',NEW.queue_item_id)); END;
CREATE TRIGGER history_music_update AFTER UPDATE ON music_history BEGIN UPDATE history_entries SET status=NEW.status,error_message=NEW.error_message,requested_name=CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END WHERE reference='music:'||NEW.id; END;
INSERT OR IGNORE INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) SELECT 'music','music:'||NEW.id,NEW.id,COALESCE((SELECT title FROM music_tracks WHERE id=NEW.track_id),'Música removida'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error_message,NEW.played_at,json_object('track_id',NEW.track_id,'artist',(SELECT artist FROM music_tracks WHERE id=NEW.track_id),'command_name',NEW.command_name,'queue_item_id',NEW.queue_item_id) FROM music_history AS NEW;
CREATE TRIGGER history_video_insert AFTER INSERT ON video_history BEGIN INSERT INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) VALUES ('video','video:'||NEW.id,NULL,json_extract(NEW.video_json,'$.title'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error,NEW.played_at,json_object('video',json(NEW.video_json),'command_name',NEW.command_name)); END;
CREATE TRIGGER history_video_update AFTER UPDATE ON video_history BEGIN UPDATE history_entries SET status=NEW.status,error_message=NEW.error,requested_name=CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END WHERE reference='video:'||NEW.id; END;
INSERT OR IGNORE INTO history_entries(category,reference,legacy_id,title,requested_by,requested_name,source,status,error_message,played_at,metadata_json) SELECT 'video','video:'||NEW.id,NULL,json_extract(NEW.video_json,'$.title'),NEW.requested_by,CASE WHEN NEW.source='web' THEN 'admin' ELSE COALESCE(NEW.requested_name,NEW.requested_by) END,NEW.source,NEW.status,NEW.error,NEW.played_at,json_object('video',json(NEW.video_json),'command_name',NEW.command_name) FROM video_history AS NEW;
