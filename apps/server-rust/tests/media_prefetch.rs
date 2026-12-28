use std::collections::HashMap;
use std::time::Duration;

use serde_json::json;
use soundbot_server::app::AppState;
use soundbot_server::config::env::Environment;
use soundbot_server::domain::prefetch::{PrefetchedVideoMedia, video_prefetch_key};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository, MediaQueueRequestContext,
};
use soundbot_server::infrastructure::repositories::video::{NewVideo, VideoRepository};
use uuid::Uuid;

fn test_state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "jwt-secret-test".to_owned());
    vars.insert("TS_HOST".to_owned(), "127.0.0.1".to_owned());
    vars.insert(
        "DATA_DIR".to_owned(),
        dir.path().to_string_lossy().into_owned(),
    );
    let env = Environment::from_map(&vars, dir.path()).expect("valid env");
    let db = Database::open_in_memory().expect("in-memory db");
    let state = AppState::new(env, db).expect("app state");
    (state, dir)
}

#[tokio::test]
async fn prefetches_only_first_queued_item_while_active_and_resyncs_on_reorder() {
    let (state, _dir) = test_state();
    let v1_id = Uuid::new_v4().to_string();
    let v2_id = Uuid::new_v4().to_string();
    let v3_id = Uuid::new_v4().to_string();

    for (id, file) in [(&v1_id, "v1.mp4"), (&v2_id, "v2.mp4"), (&v3_id, "v3.mp4")] {
        std::fs::write(
            state.env.storage.videos_dir.join(file),
            b"dummy-video-bytes",
        )
        .expect("write video");
        VideoRepository::new(state.db.clone())
            .insert(&NewVideo {
                id: id.clone(),
                title: format!("Video {file}"),
                description: String::new(),
                stored_filename: file.to_owned(),
                mime_type: "video/mp4".to_owned(),
                duration: 30.0,
                width: 1280,
                height: 720,
                fps: 24.0,
                size_bytes: 17,
            })
            .expect("insert video");
    }

    let repo = VideoRepository::new(state.db.clone());
    let v1 = repo.get(&v1_id).expect("v1").expect("v1 exists").item;
    let v2 = repo.get(&v2_id).expect("v2").expect("v2 exists").item;
    let v3 = repo.get(&v3_id).expect("v3").expect("v3 exists").item;

    let queue_repo = MediaQueueRepository::new(state.db.clone());
    let q2_id = Uuid::new_v4().to_string();
    let q3_id = Uuid::new_v4().to_string();

    for (qid, video) in [(&q2_id, &v2), (&q3_id, &v3)] {
        queue_repo
            .add(
                &MediaQueueRecord {
                    id: qid.clone(),
                    kind: "video".to_owned(),
                    target_adapter: soundbot_server::domain::history::MediaTarget::TeamSpeak,
                    resource_id: Some(video.id.clone()),
                    provider: Some(video.provider.clone()),
                    payload: json!(video),
                    request: MediaQueueRequestContext {
                        requested_by: "web".to_owned(),
                        requested_name: Some("admin".to_owned()),
                        source: "web".to_owned(),
                        command_name: None,
                        command_id: None,
                        channel_id: None,
                        correlation_id: None,
                    },
                },
                false,
                MAX_UNIFIED_QUEUE_SIZE,
            )
            .expect("enqueue");
    }

    // 1. Nothing playing -> must NOT prefetch.
    state.prefetch.sync(&state);
    assert!(state.prefetch.snapshot().is_none());

    // 2. Start playing v1 -> prefetch must prepare ONLY the head (q2 / v2).
    let _ = state.video_player.start(v1);
    state.prefetch.sync(&state);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let snap = state.prefetch.snapshot().expect("prefetch snapshot");
    assert_eq!(snap.item_id, q2_id);
    assert_eq!(snap.kind, "video");
    assert!(snap.ready);

    // 3. Reorder queue so q3 becomes head -> prefetch must switch from q2 to q3.
    queue_repo
        .reorder(&[q3_id.clone(), q2_id.clone()])
        .expect("reorder");
    state.prefetch.sync(&state);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let snap2 = state.prefetch.snapshot().expect("prefetch snapshot 2");
    assert_eq!(snap2.item_id, q3_id);
    assert!(snap2.ready);

    // 4. Consume prefetched video media for v3 -> returns ready LocalFile immediately.
    let consumed = state
        .prefetch
        .take_video_media(&video_prefetch_key(&v3))
        .await;
    assert!(matches!(consumed, Some(PrefetchedVideoMedia::LocalFile(_))));
    assert!(state.prefetch.snapshot().is_none());
}
