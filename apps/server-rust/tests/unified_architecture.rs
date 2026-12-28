use std::collections::HashMap;

use serde_json::json;
use soundbot_server::app::AppState;
use soundbot_server::config::env::Environment;
use soundbot_server::domain::history::{
    HistoryCategory, HistoryFilter, HistoryMetadata, HistorySource, HistoryStatus, NewHistoryEntry,
    new_uuid_v7,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::history::HistoryRepository;
use soundbot_server::infrastructure::repositories::queue::{
    MediaQueueRecord, MediaQueueRequestContext,
};
use soundbot_server::infrastructure::repositories::video::{NewVideo, VideoRepository};
use soundbot_server::shared::pagination::Pagination;

fn test_state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "jwt-secret-test".to_owned());
    vars.insert(
        "DATA_DIR".to_owned(),
        dir.path().to_string_lossy().into_owned(),
    );
    let env = Environment::from_map(&vars, dir.path()).expect("valid env");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

#[test]
fn unified_history_supports_all_categories_transitions_idempotency_and_correlation() {
    let (state, _dir) = test_state();
    let repo = HistoryRepository::new(state.db);
    let corr = new_uuid_v7();
    let qid = new_uuid_v7();

    // Record across all 6 categories.
    for (cat, action, title) in [
        (HistoryCategory::Sound, "sound.play", "Buzina"),
        (HistoryCategory::Music, "music.play", "Bohemian Rhapsody"),
        (HistoryCategory::Video, "video.play", "Trailer"),
        (HistoryCategory::Voice, "music.play", "Tocar música"),
        (HistoryCategory::Tts, "tts.speak", "Como posso ajudar?"),
        (HistoryCategory::Bot, "bot.move", "Sala Geral"),
    ] {
        let id = repo
            .record(&NewHistoryEntry {
                category: cat,
                action: action.to_owned(),
                status: HistoryStatus::Pending,
                title: title.to_owned(),
                resource_id: Some("res-1".to_owned()),
                queue_item_id: (cat == HistoryCategory::Music).then(|| qid.clone()),
                correlation_id: Some(corr.clone()),
                requested_by: "user-1".to_owned(),
                requested_name: Some("Leonardo".to_owned()),
                source: HistorySource::Voice,
                target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
                channel_id: Some("42".to_owned()),
                provider: Some("youtube_music".to_owned()),
                error_message: None,
                metadata: HistoryMetadata::Empty {},
            })
            .expect("record history");
        assert_ne!(id, "");
    }

    // Idempotency: recording again with the same queue_item_id must NOT duplicate.
    let dup_id = repo
        .record(&NewHistoryEntry {
            category: HistoryCategory::Music,
            action: "music.play".to_owned(),
            status: HistoryStatus::Playing,
            title: "Bohemian Rhapsody".to_owned(),
            resource_id: Some("res-1".to_owned()),
            queue_item_id: Some(qid),
            correlation_id: Some(corr.clone()),
            requested_by: "user-1".to_owned(),
            requested_name: Some("Leonardo".to_owned()),
            source: HistorySource::Voice,
            target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
            channel_id: Some("42".to_owned()),
            provider: Some("youtube_music".to_owned()),
            error_message: None,
            metadata: HistoryMetadata::Empty {},
        })
        .expect("idempotent record");

    let correlated = repo.by_correlation(&corr).expect("by_correlation");
    assert_eq!(
        correlated.len(),
        6,
        "queue_item_id must prevent duplicate rows"
    );

    // Valid lifecycle transitions: pending -> playing -> completed; invalid: completed -> playing.
    repo.transition(&dup_id, HistoryStatus::Playing, None)
        .expect("pending -> playing");
    repo.transition(&dup_id, HistoryStatus::Completed, None)
        .expect("playing -> completed");
    assert!(
        repo.transition(&dup_id, HistoryStatus::Playing, None)
            .is_err(),
        "completed -> playing must be rejected"
    );

    // Structured filters work cleanly.
    let page = repo
        .paginate(
            Pagination {
                page: 1,
                limit: 20,
                offset: 0,
            },
            &HistoryFilter {
                category: Some(HistoryCategory::Music),
                status: Some(HistoryStatus::Completed),
                provider: Some("youtube_music".to_owned()),
                correlation_id: Some(corr),
                ..Default::default()
            },
        )
        .expect("paginate filtered");
    assert_eq!(page.meta.total, 1);
    assert_eq!(page.data[0].title, "Bohemian Rhapsody");
    assert!(page.data[0].created_at.ends_with('Z'));
}

#[test]
fn sqlite_constraints_match_rust_domain_enums_and_reject_invalid_values() {
    let (state, _dir) = test_state();
    let db = state.db;

    // Every Rust enum variant is accepted by SQLite CHECK constraints.
    for cat in HistoryCategory::ALL {
        let id = new_uuid_v7();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO history (id, category, action, status, title, requested_by, source) \
                 VALUES (?1, ?2, 'test.action', 'completed', 't', 'u', 'system')",
                rusqlite::params![id, cat.as_str()],
            )
        })
        .expect("valid category");
    }
    for status in HistoryStatus::ALL {
        let id = new_uuid_v7();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO history (id, category, action, status, title, requested_by, source) \
                 VALUES (?1, 'bot', 'test.action', ?2, 't', 'u', 'system')",
                rusqlite::params![id, status.as_str()],
            )
        })
        .expect("valid status");
    }

    // Invalid category, status, and non-object JSON are rejected by SQLite.
    assert!(
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO history (id, category, action, status, title, requested_by, source) \
                 VALUES ('bad-1', 'invalid_cat', 'a', 'completed', 't', 'u', 'web')",
                [],
            )
        })
        .is_err()
    );
    assert!(
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO history (id, category, action, status, title, requested_by, source, metadata_json) \
                 VALUES ('bad-2', 'bot', 'a', 'completed', 't', 'u', 'web', '[1,2,3]')",
                [],
            )
        })
        .is_err()
    );
}

#[test]
fn queue_manager_operations_and_videos_duration_ms_roundtrip() {
    let (state, _dir) = test_state();
    let corr = new_uuid_v7();
    let id1 = new_uuid_v7();
    let id2 = new_uuid_v7();

    let rec1 = MediaQueueRecord {
        id: id1.clone(),
        kind: "music".to_owned(),
        target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
        resource_id: Some("10".to_owned()),
        provider: Some("youtube".to_owned()),
        payload: json!({ "musicId": 10 }),
        request: MediaQueueRequestContext {
            requested_by: "admin".to_owned(),
            requested_name: Some("Admin".to_owned()),
            source: "web".to_owned(),
            command_name: None,
            command_id: None,
            channel_id: None,
            correlation_id: Some(corr.clone()),
        },
    };
    let rec2 = MediaQueueRecord {
        id: id2.clone(),
        kind: "video".to_owned(),
        target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
        resource_id: Some("vid-1".to_owned()),
        provider: Some("local".to_owned()),
        payload: json!({ "id": "vid-1", "title": "Clip", "durationMs": 42_500 }),
        request: MediaQueueRequestContext {
            requested_by: "admin".to_owned(),
            requested_name: Some("Admin".to_owned()),
            source: "web".to_owned(),
            command_name: None,
            command_id: None,
            channel_id: None,
            correlation_id: Some(corr),
        },
    };

    state
        .queue
        .enqueue(&state, &rec1, false)
        .expect("enqueue 1");
    state
        .queue
        .enqueue(&state, &rec2, false)
        .expect("enqueue 2");
    assert_eq!(state.queue.count().expect("count"), 2);

    state
        .queue
        .reorder(&state, &[id2.clone(), id1.clone()])
        .expect("reorder");
    assert_eq!(state.queue.peek().expect("peek").expect("head").id, id2);

    let video_next = state
        .queue
        .dequeue_video()
        .expect("dequeue video")
        .expect("video");
    assert_eq!(video_next.id, id2);
    let audio_next = state
        .queue
        .dequeue_audio()
        .expect("dequeue audio")
        .expect("audio");
    assert_eq!(audio_next.id, id1);
    assert_eq!(state.queue.count().expect("empty"), 0);

    // videos.duration_ms roundtrip (12.345s -> 12345 ms -> 12.345s).
    let video_repo = VideoRepository::new(state.db);
    let inserted = video_repo
        .insert(&NewVideo {
            id: new_uuid_v7(),
            title: "Duration MS Test".to_owned(),
            description: String::new(),
            stored_filename: "duration_test.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration: 12.345,
            width: 1280,
            height: 720,
            fps: 30.0,
            size_bytes: 1024,
        })
        .expect("insert video");
    assert!((inserted.duration - 12.345).abs() < 0.002);
}
