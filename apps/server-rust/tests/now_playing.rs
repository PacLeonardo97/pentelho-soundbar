use std::collections::HashMap;
use std::io::Cursor;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::json;
use soundbot_server::app::{AppState, build_router};
use soundbot_server::config::env::Environment;
use soundbot_server::domain::audio::ogg_opus::OggOpusReader;
use soundbot_server::domain::now_playing::{
    AudioSessionMeta, MAX_BROWSER_AUDIO_LISTENERS, NowPlayingMediaType, NowPlayingState,
    NowPlayingTransport,
};
use soundbot_server::infrastructure::db::Database;
use soundbot_server::infrastructure::media::webrtc_publisher::{
    ConsumerKind, IceConfig, WebRtcPublisher,
};
use tower::ServiceExt;

fn test_app_with_state() -> (axum::Router, AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut vars = HashMap::new();
    vars.insert("NODE_ENV".to_owned(), "test".to_owned());
    vars.insert("ADMIN_USERNAME".to_owned(), "admin".to_owned());
    vars.insert("ADMIN_PASSWORD".to_owned(), "secret123".to_owned());
    vars.insert("JWT_SECRET".to_owned(), "test-jwt-secret".to_owned());

    let env = Environment::from_map(&vars, dir.path()).expect("env");
    let db = Database::open_in_memory().expect("db");
    let state = AppState::new(env, db).expect("state");
    let router = build_router(state.clone());
    (router, state, dir)
}

async fn login_cookie(app: &axum::Router) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "username": "admin",
                        "password": "secret123"
                    }))
                    .expect("json"),
                ))
                .expect("req"),
        )
        .await
        .expect("login");
    assert_eq!(res.status(), StatusCode::OK);
    let raw_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .expect("set-cookie")
        .to_str()
        .expect("cookie str");
    raw_cookie.split(';').next().expect("sid cookie").to_owned()
}

fn sample_music_meta(title: &str) -> AudioSessionMeta {
    AudioSessionMeta {
        media_type: NowPlayingMediaType::Music,
        title: title.to_owned(),
        artist: Some("Queen".to_owned()),
        album: Some("A Night at the Opera".to_owned()),
        source: "youtube".to_owned(),
        requested_by: Some("admin".to_owned()),
        duration_ms: Some(355_000),
    }
}

async fn decode_all_ogg_opus_packets(bytes: Vec<u8>) -> Vec<Vec<u8>> {
    let mut reader = OggOpusReader::new(Cursor::new(bytes)).expect("ogg opus reader");
    let mut packets = Vec::new();
    while let Some(pkt) = reader.next_packet().await.expect("ogg opus packet") {
        packets.push(pkt);
    }
    packets
}

#[tokio::test]
async fn now_playing_endpoints_require_authentication() {
    let (app, _state, _dir) = test_app_with_state();

    for (method, uri) in [
        ("GET", "/api/now-playing/stream"),
        ("POST", "/api/now-playing/video/offer"),
        ("POST", "/api/now-playing/video/answer"),
        ("POST", "/api/now-playing/video/ice"),
        (
            "DELETE",
            "/api/now-playing/video/viewers/4611686018427387905",
        ),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .expect("response");
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "expected 401 for unauthenticated {method} {uri}"
        );
    }
}

#[tokio::test]
async fn now_playing_http_polling_route_removed_and_no_volume_or_mute_endpoints() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    // Initial state is served exclusively via WebSocket (`now_playing.snapshot`);
    // legacy HTTP polling route GET /api/now-playing must no longer exist.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/now-playing")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("snapshot");
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let snap = state.now_playing.snapshot();
    assert!(!snap.active);
    assert_eq!(snap.state, NowPlayingState::Idle);
    assert!(snap.session_id.is_none());
    assert!(snap.transport.is_none());
    assert_eq!(snap.listeners, 0);

    // Backend must never expose local browser volume or mute controls.
    for uri in ["/api/now-playing/volume", "/api/now-playing/mute"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header(header::COOKIE, &cookie)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"volume":50}"#))
                    .expect("req"),
            )
            .await
            .expect("res");
        assert_eq!(
            res.status(),
            StatusCode::NOT_FOUND,
            "unexpected backend volume/mute endpoint at {uri}"
        );
    }
}

async fn open_stream(
    app: &axum::Router,
    cookie: &str,
    session_id: &str,
) -> axum::response::Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_id}"))
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .expect("stream req"),
        )
        .await
        .expect("stream res")
}

#[tokio::test]
async fn now_playing_audio_stream_valid_ogg_opus_multi_listener_and_mid_stream_join() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    let started = state
        .now_playing
        .start_audio_session(sample_music_meta("Bohemian Rhapsody"));
    let session_id = started.session_id.clone().expect("session_id");
    assert!(started.active);
    assert_eq!(started.media_type, Some(NowPlayingMediaType::Music));
    match started.transport.as_ref().expect("transport") {
        NowPlayingTransport::HttpOggOpus {
            stream_url,
            mime_type,
            ..
        } => {
            assert_eq!(
                stream_url,
                &format!("/api/now-playing/stream?sessionId={session_id}")
            );
            assert_eq!(mime_type, "audio/ogg; codecs=opus");
        }
        other @ (NowPlayingTransport::WebRtc { .. } | NowPlayingTransport::HttpWebm { .. }) => {
            panic!("expected HttpOggOpus transport, got {other:?}")
        }
    }

    // Listener 1 joins from the beginning of the stream.
    let res1 = open_stream(&app, &cookie, &session_id).await;
    assert_eq!(res1.status(), StatusCode::OK);
    assert_eq!(
        res1.headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("audio/ogg; codecs=opus")
    );
    assert_eq!(
        res1.headers()
            .get("x-now-playing-session")
            .and_then(|v| v.to_str().ok()),
        Some(session_id.as_str())
    );
    assert_eq!(state.now_playing.audio_listener_count(), 1);

    let frame1 = vec![0xf8, 0xff, 0xfe, 0x01];
    let frame2 = vec![0xf8, 0xff, 0xfe, 0x02];
    let frame3 = vec![0xf8, 0xff, 0xfe, 0x03];
    state.now_playing.publish_opus_frame(&frame1);
    state.now_playing.publish_opus_frame(&frame2);
    state.now_playing.publish_opus_frame(&frame3);

    // Listener 2 joins mid-stream.
    let res2 = open_stream(&app, &cookie, &session_id).await;
    assert_eq!(res2.status(), StatusCode::OK);
    assert_eq!(state.now_playing.audio_listener_count(), 2);

    // Authoritative service snapshot (pushed over WebSocket) reflects live listeners & position.
    state
        .now_playing
        .update_audio_position(12_340, Some(355_000));
    let snap = state.now_playing.snapshot();
    assert_eq!(snap.listeners, 2);
    assert_eq!(snap.position_ms, Some(12_340));

    let frame4 = vec![0xf8, 0xff, 0xfe, 0x04];
    let frame5 = vec![0xf8, 0xff, 0xfe, 0x05];
    state.now_playing.publish_opus_frame(&frame4);
    state.now_playing.publish_opus_frame(&frame5);

    // End session -> both HTTP streams must emit Ogg EOS and terminate cleanly.
    let ended = state.now_playing.end_audio_session(None);
    assert!(!ended.active);
    assert_eq!(ended.state, NowPlayingState::Idle);

    let bytes1 = res1
        .into_body()
        .collect()
        .await
        .expect("body1")
        .to_bytes()
        .to_vec();
    let bytes2 = res2
        .into_body()
        .collect()
        .await
        .expect("body2")
        .to_bytes()
        .to_vec();

    // Validate RFC 7845/3533 Ogg/Opus pages using the real OggOpusReader.
    let packets1 = decode_all_ogg_opus_packets(bytes1).await;
    let packets2 = decode_all_ogg_opus_packets(bytes2).await;

    assert_eq!(
        packets1,
        vec![frame1, frame2, frame3, frame4.clone(), frame5.clone()]
    );
    assert_eq!(packets2, vec![frame4, frame5]);

    // Yield once so spawned producer tasks drop their RAII guards.
    tokio::task::yield_now().await;
    assert_eq!(state.now_playing.audio_listener_count(), 0);
}

#[tokio::test]
async fn now_playing_session_switch_closes_previous_stream_and_rejects_stale_session_id() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    // Idle stream request -> 409 Conflict.
    let idle_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/now-playing/stream")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(idle_res.status(), StatusCode::CONFLICT);

    let session_a = state
        .now_playing
        .start_audio_session(sample_music_meta("Track A"))
        .session_id
        .expect("session_a");
    let res_a = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_a}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req_a"),
        )
        .await
        .expect("res_a");
    assert_eq!(res_a.status(), StatusCode::OK);
    state.now_playing.publish_opus_frame(&[0xf8, 0xaa, 0xbb]);

    // Switching to Track B terminates Track A's stream cleanly.
    let session_b = state
        .now_playing
        .start_audio_session(sample_music_meta("Track B"))
        .session_id
        .expect("session_b");
    assert_ne!(session_a, session_b);

    let bytes_a = res_a
        .into_body()
        .collect()
        .await
        .expect("body_a")
        .to_bytes()
        .to_vec();
    let packets_a = decode_all_ogg_opus_packets(bytes_a).await;
    assert_eq!(packets_a, vec![vec![0xf8, 0xaa, 0xbb]]);

    // Stale session A ID is now rejected with 409 Conflict.
    let stale_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_a}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("stale req"),
        )
        .await
        .expect("stale res");
    assert_eq!(stale_res.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn now_playing_enforces_listener_cap_and_releases_slots_on_drop() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    let session_id = state
        .now_playing
        .start_audio_session(sample_music_meta("Capacity Test"))
        .session_id
        .expect("session_id");

    let mut held_guards = Vec::with_capacity(MAX_BROWSER_AUDIO_LISTENERS);
    for _ in 0..MAX_BROWSER_AUDIO_LISTENERS {
        let (_, _rx, guard) = state
            .now_playing
            .subscribe_audio(Some(&session_id))
            .expect("within capacity");
        held_guards.push(guard);
    }
    assert_eq!(
        state.now_playing.audio_listener_count(),
        MAX_BROWSER_AUDIO_LISTENERS
    );

    // One more listener over HTTP must be rejected with 503 Service Unavailable.
    let overflow = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_id}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("overflow req"),
        )
        .await
        .expect("overflow res");
    assert_eq!(overflow.status(), StatusCode::SERVICE_UNAVAILABLE);

    // Dropping one listener immediately frees a slot.
    held_guards.pop();
    let ok_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_id}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("ok req"),
        )
        .await
        .expect("ok res");
    assert_eq!(ok_res.status(), StatusCode::OK);

    drop(held_guards);
    state.now_playing.end_audio_session(None);
    let _ = ok_res.into_body().collect().await;
    tokio::task::yield_now().await;
    assert_eq!(state.now_playing.audio_listener_count(), 0);
}

#[tokio::test]
async fn now_playing_lagged_listener_recovers_without_blocking_publisher() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    let session_id = state
        .now_playing
        .start_audio_session(sample_music_meta("Lag Resilience"))
        .session_id
        .expect("session_id");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/now-playing/stream?sessionId={session_id}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("req"),
        )
        .await
        .expect("res");
    assert_eq!(res.status(), StatusCode::OK);

    // Publish 400 frames synchronously (> 256 broadcast buffer) without reading the HTTP body.
    // This must never block or panic, preserving TeamSpeak isolation.
    for seq in 0u16..400 {
        let mut frame = vec![0xf8, 0x00];
        frame.extend_from_slice(&seq.to_be_bytes());
        state.now_playing.publish_opus_frame(&frame);
    }
    state.now_playing.end_audio_session(None);

    let bytes = res
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    let packets = decode_all_ogg_opus_packets(bytes).await;
    assert!(
        !packets.is_empty(),
        "lagged listener should still receive recent frames"
    );
    let last = packets.last().expect("last packet");
    assert_eq!(last, &[0xf8, 0x00, 0x01, 0x8f]); // 399 == 0x018f
}

#[tokio::test]
async fn now_playing_pause_resume_emits_ws_updates() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;
    let mut ws_rx = state.ws_tx.subscribe();

    let _ = state
        .now_playing
        .start_audio_session(sample_music_meta("Pause Resume"));

    let pause_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/playback/pause")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("pause"),
        )
        .await
        .expect("pause res");
    assert_eq!(pause_res.status(), StatusCode::OK);

    let resume_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/playback/resume")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("resume"),
        )
        .await
        .expect("resume res");
    assert_eq!(resume_res.status(), StatusCode::OK);

    let mut states = Vec::new();
    while let Ok(msg) = ws_rx.try_recv() {
        if msg.event_type == "now_playing.updated"
            && let Some(st) = msg.payload["state"].as_str()
        {
            states.push(st.to_owned());
        }
    }
    assert_eq!(states, vec!["paused".to_owned(), "playing".to_owned()]);
}

#[tokio::test]
async fn now_playing_video_signaling_validation_and_isolated_viewer_namespace() {
    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    // No active video -> 409 Conflict.
    let offer_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/now-playing/video/offer")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("offer"),
        )
        .await
        .expect("offer res");
    assert_eq!(offer_res.status(), StatusCode::CONFLICT);

    // Invalid viewerId -> 400 Bad Request.
    let bad_answer = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/now-playing/video/answer")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"viewerId":"not-a-number","sdp":"v=0"}"#))
                .expect("bad answer"),
        )
        .await
        .expect("bad answer res");
    assert_eq!(bad_answer.status(), StatusCode::BAD_REQUEST);

    // Empty ICE candidate -> 400 Bad Request.
    let bad_ice = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/now-playing/video/ice")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"viewerId":"4611686018427387905","candidate":"   "}"#,
                ))
                .expect("bad ice"),
        )
        .await
        .expect("bad ice res");
    assert_eq!(bad_ice.status(), StatusCode::BAD_REQUEST);

    // Browser viewer IDs live in an isolated high-bit namespace far above TeamSpeak u16 IDs.
    let id1 = state.now_playing.next_browser_viewer_id();
    let id2 = state.now_playing.next_browser_viewer_id();
    assert!(id1 >= (1u64 << 62));
    assert_eq!(id2, id1 + 1);

    // Verify the shared StreamForge WebRtcPublisher accepts isolated browser viewer IDs.
    let publisher = WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    });
    let sdp = publisher
        .create_offer_for_consumer(id1, ConsumerKind::Browser, None)
        .await
        .expect("browser webrtc offer");
    assert!(sdp.contains("v=0"));
    assert!(sdp.contains("m=audio"));
    assert!(sdp.contains("m=video"));
    assert_eq!(publisher.viewer_count().await, 1);
    assert_eq!(publisher.viewer_count_by(ConsumerKind::Browser), 1);
    publisher.remove_viewer(id1).await;
    assert_eq!(publisher.viewer_count().await, 0);
}

#[tokio::test]
async fn audio_distributor_isolates_adapter_failures_across_browser_teamspeak_and_app() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use soundbot_server::domain::media::{
        AudioDistributor, AudioOutputAdapter, AudioTargets, BrowserAudioAdapter,
    };
    use soundbot_server::domain::now_playing::NowPlayingService;

    struct MockAdapter {
        name: &'static str,
        available: AtomicBool,
        fail: AtomicBool,
        received: AtomicUsize,
    }

    impl AudioOutputAdapter for MockAdapter {
        fn name(&self) -> &'static str {
            self.name
        }
        fn is_available(&self) -> bool {
            self.available.load(Ordering::SeqCst)
        }
        fn send_opus_frame<'a>(
            &'a self,
            _frame: Arc<[u8]>,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            if self.fail.load(Ordering::SeqCst) {
                return Box::pin(std::future::ready(Err("adapter send failed".to_owned())));
            }
            self.received.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    let now_playing = NowPlayingService::new();
    let sid = now_playing
        .start_audio_session(sample_music_meta("Multi-Consumer"))
        .session_id
        .expect("sid");
    let (_, mut browser_rx, _guard) = now_playing
        .subscribe_audio(Some(&sid))
        .expect("browser subscribe");

    let ts = Arc::new(MockAdapter {
        name: "teamspeak",
        available: AtomicBool::new(false),
        fail: AtomicBool::new(false),
        received: AtomicUsize::new(0),
    });
    let discord = Arc::new(MockAdapter {
        name: "discord",
        available: AtomicBool::new(true),
        fail: AtomicBool::new(false),
        received: AtomicUsize::new(0),
    });

    let distributor = AudioDistributor::new();
    distributor.register(Arc::clone(&ts) as Arc<dyn AudioOutputAdapter>);
    distributor.register(Arc::new(BrowserAudioAdapter::new(now_playing.clone())));
    distributor.register(Arc::clone(&discord) as Arc<dyn AudioOutputAdapter>);

    // 1. Browser + Discord while TeamSpeak is disconnected.
    let enqueued = distributor.dispatch_opus_frame(&Arc::from([0xf8u8, 0x01]));
    assert_eq!(enqueued, 2);
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(ts.received.load(Ordering::SeqCst), 0);
    assert_eq!(discord.received.load(Ordering::SeqCst), 1);
    assert!(browser_rx.try_recv().is_ok());

    // 2. Simultaneous: TeamSpeak connects and receives alongside Browser + Discord.
    ts.available.store(true, Ordering::SeqCst);
    let enqueued = distributor.dispatch_opus_frame(&Arc::from([0xf8u8, 0x02]));
    assert_eq!(enqueued, 3);
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(ts.received.load(Ordering::SeqCst), 1);
    assert_eq!(discord.received.load(Ordering::SeqCst), 2);
    assert!(browser_rx.try_recv().is_ok());

    // 3. Fault isolation: TeamSpeak fails mid-stream -> Browser + Discord still receive uninterrupted.
    ts.fail.store(true, Ordering::SeqCst);
    let enqueued = distributor.dispatch_opus_frame(&Arc::from([0xf8u8, 0x03]));
    assert_eq!(enqueued, 3);
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(discord.received.load(Ordering::SeqCst), 3);
    assert!(browser_rx.try_recv().is_ok());

    // A future explicit selection must not leak audio to other connected outputs.
    let enqueued =
        distributor.dispatch_to(AudioTargets::Only(&["discord"]), &Arc::from([0xf8u8, 0x04]));
    assert_eq!(enqueued, 1);
    let enqueued = distributor.dispatch_to(AudioTargets::Only(&[]), &Arc::from([0xf8u8, 0x05]));
    assert_eq!(enqueued, 0);
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    assert_eq!(discord.received.load(Ordering::SeqCst), 4);
    assert!(browser_rx.try_recv().is_err());

    distributor.shutdown();
}

#[tokio::test]
async fn slow_audio_consumer_never_blocks_fast_consumers_and_drops_on_bounded_queue() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use soundbot_server::domain::media::{
        AUDIO_ADAPTER_QUEUE_CAPACITY, AudioDistributor, AudioOutputAdapter,
    };

    struct SlowAdapter {
        gate: Arc<tokio::sync::Notify>,
    }
    impl AudioOutputAdapter for SlowAdapter {
        fn name(&self) -> &'static str {
            "slow_consumer"
        }
        fn is_available(&self) -> bool {
            true
        }
        fn send_opus_frame<'a>(
            &'a self,
            _frame: Arc<[u8]>,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            let gate = Arc::clone(&self.gate);
            Box::pin(async move {
                gate.notified().await;
                Ok(())
            })
        }
    }

    struct FastAdapter {
        count: Arc<AtomicUsize>,
    }
    impl AudioOutputAdapter for FastAdapter {
        fn name(&self) -> &'static str {
            "fast_consumer"
        }
        fn is_available(&self) -> bool {
            true
        }
        fn send_opus_frame<'a>(
            &'a self,
            _frame: Arc<[u8]>,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
            self.count.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    let gate = Arc::new(tokio::sync::Notify::new());
    let fast_count = Arc::new(AtomicUsize::new(0));
    let distributor = AudioDistributor::new();
    distributor.register(Arc::new(SlowAdapter {
        gate: Arc::clone(&gate),
    }));
    distributor.register(Arc::new(FastAdapter {
        count: Arc::clone(&fast_count),
    }));

    let total_frames = AUDIO_ADAPTER_QUEUE_CAPACITY + 20;
    let started = Instant::now();
    for i in 0..total_frames {
        let _ = distributor.dispatch_opus_frame(&Arc::from([0xf8u8, u8::try_from(i).unwrap_or(0)]));
        tokio::task::yield_now().await;
    }
    // Dispatching must remain non-blocking even while slow_consumer is completely stalled.
    assert!(
        started.elapsed() < std::time::Duration::from_millis(200),
        "dispatch blocked on slow consumer: {:?}",
        started.elapsed()
    );

    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert_eq!(fast_count.load(Ordering::SeqCst), total_frames);
    assert!(
        distributor.dropped_frames("slow_consumer") > 0,
        "slow consumer must drop overflow frames on its own bounded queue"
    );
    assert_eq!(distributor.dropped_frames("fast_consumer"), 0);

    // Unregistering cancels the slow adapter cleanly.
    assert!(distributor.unregister("slow_consumer"));
    gate.notify_waiters();
    distributor.shutdown();
}

#[tokio::test]
async fn video_distributor_supports_generic_adapters_mid_session_reconnect_and_session_switches() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};

    use soundbot_server::domain::history::MediaTarget;
    use soundbot_server::domain::media::{VideoDistributor, VideoOutputAdapter, VideoSessionInfo};
    use soundbot_server::infrastructure::media::webm_stream::LiveWebmStream;

    struct RecordingVideoAdapter {
        name: &'static str,
        target: MediaTarget,
        events: Arc<Mutex<Vec<String>>>,
    }

    impl VideoOutputAdapter for RecordingVideoAdapter {
        fn name(&self) -> &'static str {
            self.name
        }
        fn target(&self) -> MediaTarget {
            self.target
        }
        fn on_session_started(&self, session: VideoSessionInfo) {
            self.events
                .lock()
                .expect("lock")
                .push(format!("start:{}:{}", self.name, session.session_id));
        }
        fn on_session_ended<'a>(
            &'a self,
            session_id: &'a str,
        ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
            self.events
                .lock()
                .expect("lock")
                .push(format!("end:{}:{session_id}", self.name));
            Box::pin(std::future::ready(()))
        }
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let dist = VideoDistributor::new();
    dist.register(Arc::new(RecordingVideoAdapter {
        name: "teamspeak",
        target: MediaTarget::TeamSpeak,
        events: Arc::clone(&events),
    }));

    let publisher = Arc::new(WebRtcPublisher::new(IceConfig {
        stun_url: String::new(),
        turn_url: String::new(),
        turn_username: String::new(),
        turn_password: String::new(),
    }));
    let media_stream = Arc::new(LiveWebmStream::new(1280, 720));

    dist.notify_session_started(VideoSessionInfo {
        session_id: "sess-a".to_owned(),
        title: "Video A".to_owned(),
        target: MediaTarget::TeamSpeak,
        publisher: Arc::clone(&publisher),
        media_stream: Arc::clone(&media_stream),
    });

    // Late-joining custom adapter attaches immediately mid-session without touching VideoPlayerService.
    dist.register(Arc::new(RecordingVideoAdapter {
        name: "mobile_app",
        target: MediaTarget::TeamSpeak,
        events: Arc::clone(&events),
    }));

    // Reconnecting an existing adapter mid-session re-delivers the active session.
    assert!(dist.reattach_adapter("teamspeak"));

    // Rapid session switch: sess-b starts before stale sess-a end arrives.
    dist.notify_session_started(VideoSessionInfo {
        session_id: "sess-b".to_owned(),
        title: "Video B".to_owned(),
        target: MediaTarget::TeamSpeak,
        publisher: Arc::clone(&publisher),
        media_stream: Arc::clone(&media_stream),
    });
    dist.notify_session_ended("sess-a").await;
    assert_eq!(
        dist.current_session().map(|s| s.session_id),
        Some("sess-b".to_owned()),
        "stale sess-a end must not clear active sess-b"
    );

    dist.notify_session_ended("sess-b").await;
    assert!(dist.current_session().is_none());

    let log = events.lock().expect("lock").clone();
    assert_eq!(
        log,
        vec![
            "start:teamspeak:sess-a",
            "start:mobile_app:sess-a",
            "start:teamspeak:sess-a",
            "start:teamspeak:sess-b",
            "start:mobile_app:sess-b",
            "end:teamspeak:sess-a",
            "end:mobile_app:sess-a",
            "end:teamspeak:sess-b",
            "end:mobile_app:sess-b",
        ]
    );
}

async fn generate_test_mp4(path: &std::path::Path) {
    let status = tokio::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=8:size=160x90:rate=24",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "8",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-y",
        ])
        .arg(path)
        .status()
        .await
        .expect("generate test mp4");
    assert!(status.success(), "ffmpeg fixture failed");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn video_broadcast_runs_without_teamspeak_and_survives_teamspeak_stream_stopped() {
    use soundbot_server::infrastructure::repositories::video::{NewVideo, VideoRepository};
    use soundbot_server::infrastructure::teamspeak::stream_signaling::StreamNotification;

    let (app, state, _dir) = test_app_with_state();
    let cookie = login_cookie(&app).await;

    let video_id = uuid::Uuid::new_v4().to_string();
    let video_file = state.env.storage.videos_dir.join("browser_only.mp4");
    generate_test_mp4(&video_file).await;

    VideoRepository::new(state.db.clone())
        .insert(&NewVideo {
            id: video_id.clone(),
            title: "Browser-Only Video".to_owned(),
            description: "No TeamSpeak required".to_owned(),
            stored_filename: "browser_only.mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration: 8.0,
            width: 160,
            height: 90,
            fps: 24.0,
            size_bytes: 1024,
        })
        .expect("insert video");

    // Start video while TeamSpeak is completely disconnected.
    assert!(!state.teamspeak.status().connected);
    let play_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/videos/player/play")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "provider": "local", "videoId": video_id, "target": "web" })
                        .to_string(),
                ))
                .expect("play"),
        )
        .await
        .expect("play res");
    assert_eq!(play_res.status(), StatusCode::OK);

    // Browser creates a WebRTC offer and connects without any TeamSpeak viewers.
    let offer_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/now-playing/video/offer")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("offer"),
        )
        .await
        .expect("offer res");
    let status = offer_res.status();
    let offer_bytes = offer_res
        .into_body()
        .collect()
        .await
        .expect("offer body")
        .to_bytes();
    assert_eq!(
        status,
        StatusCode::OK,
        "offer failed with body: {}",
        String::from_utf8_lossy(&offer_bytes)
    );
    let offer_json: serde_json::Value = serde_json::from_slice(&offer_bytes).expect("offer json");
    assert!(offer_json["sdp"].as_str().unwrap_or("").contains("m=video"));
    assert!(
        offer_json["iceServers"].is_array(),
        "video offer must include iceServers array"
    );
    let viewer_id = offer_json["viewerId"].as_str().expect("viewerId");

    // TeamSpeak StreamStopped notification must NEVER kill the global video session.
    state
        .teamspeak_video
        .handle_notification(
            &state,
            StreamNotification::StreamStopped {
                stream_id: "ts-stream-unrelated".to_owned(),
                reason: 0,
            },
        )
        .await;
    let snap = state.now_playing.snapshot();
    assert!(snap.active);
    assert_eq!(snap.media_type, Some(NowPlayingMediaType::Video));
    assert_eq!(snap.listeners, 1);

    // Clean disconnect of browser viewer + stop broadcast.
    let del_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/now-playing/video/viewers/{viewer_id}"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("del"),
        )
        .await
        .expect("del res");
    assert_eq!(del_res.status(), StatusCode::OK);

    let stop_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/videos/player/stop")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .expect("stop"),
        )
        .await
        .expect("stop res");
    assert_eq!(stop_res.status(), StatusCode::OK);
    assert!(!state.now_playing.snapshot().active);
}
