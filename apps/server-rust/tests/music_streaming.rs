use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use soundbot_server::app::AppState;
use soundbot_server::config::env::Environment;
use soundbot_server::domain::audio::ogg_opus::OggOpusReader;
use soundbot_server::domain::audio::playback::PlaybackManager;
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::music_provider::resolve_audio_stream_url;
use soundbot_server::infrastructure::repositories::music::{MusicRepository, NewMusicTrack};
use tokio::process::Command;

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

#[test]
fn music_track_without_artist_defaults_instead_of_not_null_error() {
    let (state, _dir) = test_state();
    let repo = MusicRepository::new(state.db.clone());
    let saved = repo
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "BZmHecQXjcY".to_owned(),
            title: "No Artist Track".to_owned(),
            artist: None,
            album: None,
            duration_ms: Some(90_000),
            thumbnail: None,
            url: "https://www.youtube.com/watch?v=BZmHecQXjcY".to_owned(),
            playable: true,
        })
        .expect("save_track must default missing artist");
    assert_eq!(saved.artist.as_deref(), Some("Desconhecido"));
    assert!(repo.get_track(saved.id).expect("get_track").is_some());
}

#[tokio::test]
async fn ffmpeg_encodes_music_audio_into_20ms_ogg_opus_frames() {
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.4",
            "-vn",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-af",
            "volume=0.800",
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-frame_duration",
            "20",
            "-application",
            "audio",
            "-vbr",
            "off",
            "-f",
            "ogg",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn ffmpeg");

    let stdout = child.stdout.take().expect("ffmpeg stdout");
    let mut reader = OggOpusReader::new(stdout).expect("bounded Opus reader");
    let mut frames = 0usize;
    while let Some(frame) = reader.next_packet().await.expect("read opus frame") {
        assert_ne!(frame.len(), 0);
        frames += 1;
    }
    let status = child.wait().await.expect("ffmpeg wait");
    assert!(status.success());
    // 0.4s at 20ms per frame ~= 20 Opus frames.
    assert!(
        frames >= 15,
        "expected at least 15 20ms Opus frames, got {frames}"
    );
}

#[tokio::test]
async fn music_worker_consumes_queue_and_emits_ws_events() {
    let (state, _dir) = test_state();
    let track = MusicRepository::new(state.db.clone())
        .save_track(&NewMusicTrack {
            provider: "youtube".to_owned(),
            provider_id: "dQw4w9WgXcQ".to_owned(),
            title: "Worker Music Test".to_owned(),
            artist: Some("Tester".to_owned()),
            album: None,
            duration_ms: Some(180_000),
            thumbnail: None,
            url: "http://127.0.0.1:1/unreachable".to_owned(),
            playable: true,
        })
        .expect("save track");

    let mut ws_rx = state.ws_tx.subscribe();
    PlaybackManager::spawn_worker(state.clone());

    state
        .playback
        .enqueue_music(
            track.id,
            "web".to_owned(),
            Some("admin".to_owned()),
            "web".to_owned(),
        )
        .expect("enqueue music");

    let mut saw_event = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if state.playback.queue_repo().count().unwrap_or(1) == 0 && saw_event {
            break;
        }
        if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(250), ws_rx.recv()).await
            && matches!(
                env.event_type.as_str(),
                "playback.started" | "playback.error" | "queue.updated"
            )
        {
            saw_event = true;
        }
    }

    assert_eq!(state.playback.queue_repo().count().expect("count"), 0);
    assert!(saw_event);
}

#[tokio::test]
#[ignore = "requires internet access for live YouTube yt-dlp stream test"]
async fn live_youtube_music_resolves_and_encodes_opus_frames() {
    let stream_url = resolve_audio_stream_url("https://www.youtube.com/watch?v=BZmHecQXjcY", 30)
        .await
        .expect("resolve live YouTube audio URL");
    assert!(stream_url.starts_with("https://"));

    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
            "-i",
            &stream_url,
            "-t",
            "1",
            "-vn",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-frame_duration",
            "20",
            "-application",
            "audio",
            "-vbr",
            "off",
            "-f",
            "ogg",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn ffmpeg");

    let stdout = child.stdout.take().expect("stdout");
    let mut reader = OggOpusReader::new(stdout).expect("bounded Opus reader");
    let mut frames = 0usize;
    while let Some(frame) = reader.next_packet().await.expect("packet") {
        assert_ne!(frame.len(), 0);
        frames += 1;
    }
    let _ = child.wait().await;
    assert!(frames >= 25, "expected >= 25 Opus frames from live YouTube");
}
