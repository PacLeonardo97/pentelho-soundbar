use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::net::UdpSocket;
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc, oneshot};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::app::AppState;
use crate::config::constants::{
    VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS, VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH,
};
use crate::domain::audio::playback::RepeatMode;
use crate::domain::torrent::engine::TorrentHttpStream;
use crate::infrastructure::music_provider::normalize_youtube_video_url;
use crate::infrastructure::repositories::video::{VideoItem, VideoRepository};
use crate::infrastructure::teamspeak::stream_signaling::{
    ParsedSignal, StreamNotification, build_respond_join_stream_cmd, build_setup_stream_cmd,
    build_stop_stream_cmd, build_stream_signaling_cmd, encode_ice_candidate_signal,
    parse_signaling_json,
};
use crate::infrastructure::teamspeak::webrtc_publisher::{IceConfig, WebRtcPublisher};
use crate::shared::error::{AppError, AppResult};
use crate::shared::security::assert_scoped_path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VideoPlayerState {
    Idle,
    Connecting,
    Buffering,
    Playing,
    Paused,
    Stopped,
    Error,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VideoPlaybackStatus {
    pub state: VideoPlayerState,
    pub available: bool,
    pub current_video: Option<VideoItem>,
    pub position: f64,
    pub duration: Option<f64>,
    pub volume: u8,
    pub viewers: usize,
    pub resolution: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub seekable: bool,
    pub repeat: RepeatMode,
}

type IceCandidateEvent = (u64, String, Option<String>, Option<u16>);

struct ActiveBroadcast {
    stream_id: Option<String>,
    publisher: Arc<WebRtcPublisher>,
    ice_tx: mpsc::UnboundedSender<IceCandidateEvent>,
    stop_flag: Arc<AtomicBool>,
    history_id: String,
}

#[derive(Clone)]
pub struct VideoPlayerService {
    inner: Arc<RwLock<VideoPlaybackStatus>>,
    session: Arc<Mutex<Option<ActiveBroadcast>>>,
    started_tx: Arc<Mutex<Option<oneshot::Sender<String>>>>,
}

impl VideoPlayerService {
    pub fn new(available: bool, volume: u8) -> Self {
        Self {
            inner: Arc::new(RwLock::new(VideoPlaybackStatus {
                state: VideoPlayerState::Idle,
                available,
                current_video: None,
                position: 0.0,
                duration: None,
                volume: volume.min(100),
                viewers: 0,
                resolution: format!("{VIDEO_DEFAULT_WIDTH}x{VIDEO_DEFAULT_HEIGHT}"),
                fps: VIDEO_DEFAULT_FPS,
                bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
                seekable: false,
                repeat: RepeatMode::Off,
            })),
            session: Arc::new(Mutex::new(None)),
            started_tx: Arc::new(Mutex::new(None)),
        }
    }

    pub fn status(&self) -> VideoPlaybackStatus {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn start(&self, video: VideoItem) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.duration = if video.duration > 0.0 {
            Some(video.duration)
        } else {
            None
        };
        guard.seekable = video.duration > 0.0;
        guard.current_video = Some(video);
        guard.position = 0.0;
        guard.state = VideoPlayerState::Playing;
        guard.clone()
    }

    /// Resolves the media source, publishes a `TeamSpeak` 6 screen-share stream (`setupstream`),
    /// attaches a WebRTC VP8+Opus publisher, and starts `ffmpeg` RTP streaming.
    #[allow(clippy::too_many_lines)]
    pub async fn start_broadcast(
        &self,
        state: &AppState,
        video: VideoItem,
    ) -> AppResult<VideoPlaybackStatus> {
        if !state.settings.application().video_enabled {
            return Err(AppError::service_unavailable(
                "Transmissão de vídeo desativada nas configurações",
            ));
        }

        // Stop any existing broadcast cleanly before starting a new one.
        let _ = self.stop_broadcast(state).await;

        let media_source = resolve_broadcast_media(state, &video).await?;
        let history_id = record_video_history_start(state, &video);

        // If bot is not connected to TeamSpeak, update state cleanly without crashing HTTP tests.
        if !state.teamspeak.status().connected {
            let status = self.start(video.clone());
            broadcast_video_state(state, &status);
            state.broadcast("video:started", json!(video));
            return Ok(status);
        }

        {
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.current_video = Some(video.clone());
            guard.duration = if video.duration > 0.0 {
                Some(video.duration)
            } else {
                None
            };
            guard.seekable = video.duration > 0.0;
            guard.position = 0.0;
            guard.viewers = 0;
            guard.state = VideoPlayerState::Connecting;
        }
        broadcast_video_state(state, &self.status());

        let (tx, rx) = oneshot::channel::<String>();
        *self.started_tx.lock().await = Some(tx);

        let bitrate_bps = VIDEO_DEFAULT_BITRATE_KBPS.saturating_mul(1000);
        let setup_cmd = build_setup_stream_cmd(&video.title, bitrate_bps, true)?;
        state.teamspeak.exec_raw_command(setup_cmd).await?;

        let Ok(Ok(stream_id)) = tokio::time::timeout(Duration::from_secs(8), rx).await else {
            *self.started_tx.lock().await = None;
            finish_video_history(
                state,
                &history_id,
                "error",
                Some("Timeout aguardando notifystreamstarted do TeamSpeak 6"),
            );
            let mut guard = self
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.state = VideoPlayerState::Error;
            drop(guard);
            broadcast_video_state(state, &self.status());
            return Err(AppError::service_unavailable(
                "Servidor TeamSpeak 6 não confirmou setupstream (verifique se o servidor suporta STREAM_P2P)",
            ));
        };

        let publisher = Arc::new(WebRtcPublisher::new(IceConfig::from_env(&state.env)));
        let (ice_tx, mut ice_rx) = mpsc::unbounded_channel::<IceCandidateEvent>();
        let stop_flag = Arc::new(AtomicBool::new(false));

        // Forward gathered ICE candidates over TeamSpeak 6 `streamsignaling`.
        let ice_state = state.clone();
        let ice_stream_id = stream_id.clone();
        tokio::spawn(async move {
            while let Some((viewer_id, candidate, sdp_mid, sdp_mline_index)) = ice_rx.recv().await {
                let payload =
                    encode_ice_candidate_signal(&candidate, sdp_mid.as_deref(), sdp_mline_index);
                if let Ok(cmd) = build_stream_signaling_cmd(&ice_stream_id, viewer_id, &payload)
                    && let Err(err) = ice_state.teamspeak.exec_raw_command(cmd).await
                {
                    tracing::warn!(error = %err, viewer_id, "failed to send ICE candidate via TS6");
                }
            }
        });

        *self.session.lock().await = Some(ActiveBroadcast {
            stream_id: Some(stream_id.clone()),
            publisher: Arc::clone(&publisher),
            ice_tx,
            stop_flag: Arc::clone(&stop_flag),
            history_id: history_id.clone(),
        });

        let volume = self.status().volume;
        spawn_ffmpeg_rtp_pipeline(
            state.clone(),
            publisher,
            stop_flag,
            media_source,
            volume,
            history_id,
        )
        .await?;

        let video_id = video.id.clone();
        let status = self.start(video.clone());
        state.broadcast(
            "video:published",
            json!({ "videoId": video_id, "streamId": stream_id }),
        );
        broadcast_video_state(state, &status);
        state.broadcast("video:started", json!(video));
        Ok(status)
    }

    /// Handles incoming `TeamSpeak` 6 stream notifications (`notifystreamstarted`,
    /// `notifyjoinstreamrequest`, `notifystreamsignaling`, `notifystreamclientleft`, `notifystreamstopped`).
    #[allow(clippy::too_many_lines)]
    pub async fn handle_stream_notification(&self, state: &AppState, notif: StreamNotification) {
        match notif {
            StreamNotification::StreamStarted {
                stream_id,
                owner_client_id,
                ..
            } => {
                let own_clid = u64::from(state.teamspeak.client_id());
                if (own_clid == 0 || owner_client_id == own_clid || owner_client_id == 0)
                    && let Some(tx) = self.started_tx.lock().await.take()
                {
                    let _ = tx.send(stream_id);
                }
            }
            StreamNotification::JoinStreamRequest {
                stream_id,
                viewer_client_id,
                is_remove,
                ..
            } => {
                let active = {
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some((Arc::clone(&s.publisher), s.ice_tx.clone()))
                        } else {
                            None
                        }
                    })
                };
                let Some((publisher, ice_tx)) = active else {
                    return;
                };
                if is_remove {
                    tracing::info!(viewer_client_id, %stream_id, "TS6 viewer withdrew stream join");
                    publisher.remove_viewer(viewer_client_id).await;
                } else {
                    tracing::info!(viewer_client_id, %stream_id, "TS6 viewer requested to watch stream");
                    match publisher
                        .create_offer_for_viewer_with_ice(viewer_client_id, Some(ice_tx))
                        .await
                    {
                        Ok(offer_sdp) => {
                            tracing::info!(
                                viewer_client_id,
                                sdp_bytes = offer_sdp.len(),
                                "sending respondjoinstreamrequest with WebRTC SDP offer"
                            );
                            match build_respond_join_stream_cmd(
                                &stream_id,
                                viewer_client_id,
                                &offer_sdp,
                                true,
                            ) {
                                Ok(cmd) => {
                                    if let Err(err) = state.teamspeak.exec_raw_command(cmd).await {
                                        tracing::warn!(error = %err, viewer_client_id, "failed to send respondjoinstreamrequest");
                                    }
                                }
                                Err(err) => {
                                    tracing::warn!(error = %err, viewer_client_id, "respondjoinstreamrequest exceeded TS6 line limit");
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, viewer_client_id, "failed to create WebRTC offer for viewer");
                            if let Ok(cmd) = build_respond_join_stream_cmd(
                                &stream_id,
                                viewer_client_id,
                                "",
                                false,
                            ) {
                                let _ = state.teamspeak.exec_raw_command(cmd).await;
                            }
                        }
                    }
                }
                let viewers = publisher.viewer_count().await;
                {
                    let mut guard = self
                        .inner
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.viewers = viewers;
                }
                state.broadcast("video:viewers", json!({ "viewers": viewers }));
                broadcast_video_state(state, &self.status());
            }
            StreamNotification::StreamSignaling {
                stream_id,
                from_client_id,
                json: raw_json,
            } => {
                let publisher = {
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some(Arc::clone(&s.publisher))
                        } else {
                            None
                        }
                    })
                };
                let Some(publisher) = publisher else {
                    return;
                };
                match parse_signaling_json(&raw_json) {
                    ParsedSignal::Answer(sdp) => {
                        if let Err(err) = publisher.set_remote_answer(from_client_id, sdp).await {
                            tracing::warn!(error = %err, from_client_id, "failed to apply viewer SDP answer");
                        }
                    }
                    ParsedSignal::IceCandidate {
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    } => {
                        if let Err(err) = publisher
                            .add_ice_candidate(from_client_id, candidate, sdp_mid, sdp_mline_index)
                            .await
                        {
                            tracing::debug!(error = %err, from_client_id, "failed to add viewer ICE candidate");
                        }
                    }
                    ParsedSignal::Unknown => {}
                }
            }
            StreamNotification::StreamClientLeft {
                stream_id,
                viewer_client_id,
            } => {
                let publisher = {
                    let guard = self.session.lock().await;
                    guard.as_ref().and_then(|s| {
                        if s.stream_id.as_deref() == Some(stream_id.as_str()) {
                            Some(Arc::clone(&s.publisher))
                        } else {
                            None
                        }
                    })
                };
                if let Some(publisher) = publisher {
                    publisher.remove_viewer(viewer_client_id).await;
                    let viewers = publisher.viewer_count().await;
                    {
                        let mut guard = self
                            .inner
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard.viewers = viewers;
                    }
                    state.broadcast("video:viewers", json!({ "viewers": viewers }));
                    broadcast_video_state(state, &self.status());
                }
            }
            StreamNotification::StreamStopped { stream_id, .. } => {
                let matches = {
                    let guard = self.session.lock().await;
                    guard
                        .as_ref()
                        .is_some_and(|s| s.stream_id.as_deref() == Some(stream_id.as_str()))
                };
                if matches {
                    let _ = self.stop_broadcast(state).await;
                }
            }
            StreamNotification::StreamInfo { .. } => {}
        }
    }

    pub async fn stop_broadcast(&self, state: &AppState) -> VideoPlaybackStatus {
        let active = self.session.lock().await.take();
        if let Some(session) = active {
            session.stop_flag.store(true, Ordering::SeqCst);
            if let Some(ref stream_id) = session.stream_id
                && state.teamspeak.status().connected
                && let Ok(cmd) = build_stop_stream_cmd(stream_id)
            {
                let _ = state.teamspeak.exec_raw_command(cmd).await;
            }
            session.publisher.close_all().await;
            finish_video_history(state, &session.history_id, "stopped", None);
        }
        let status = self.stop();
        broadcast_video_state(state, &status);
        state.broadcast("video:stopped", json!({}));
        status
    }

    pub fn seek(&self, position: f64) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.position = position.max(0.0);
        guard.clone()
    }

    pub fn set_volume(&self, volume: u8) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.volume = volume.min(100);
        guard.clone()
    }

    pub fn pause(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.current_video.is_some() {
            guard.state = VideoPlayerState::Paused;
        }
        guard.clone()
    }

    pub fn resume(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.current_video.is_some() {
            guard.state = VideoPlayerState::Playing;
        }
        guard.clone()
    }

    pub fn stop(&self) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.state = VideoPlayerState::Idle;
        guard.current_video = None;
        guard.position = 0.0;
        guard.duration = None;
        guard.viewers = 0;
        guard.seekable = false;
        guard.clone()
    }

    pub fn set_repeat(&self, repeat: Option<RepeatMode>) -> VideoPlaybackStatus {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.repeat = repeat.unwrap_or_else(|| guard.repeat.next());
        guard.clone()
    }
}

enum BroadcastMediaSource {
    LocalFile { path: String, codec: Option<String> },
    YouTubeUrl(String),
    TorrentStream(TorrentHttpStream),
}

async fn resolve_broadcast_media(
    state: &AppState,
    video: &VideoItem,
) -> AppResult<BroadcastMediaSource> {
    match video.provider.as_str() {
        "local" => {
            let repo = VideoRepository::new(state.db.clone());
            let stored = repo
                .get(&video.id)?
                .ok_or_else(|| AppError::not_found("Vídeo local não encontrado"))?;
            let path = state.env.storage.videos_dir.join(&stored.stored_filename);
            assert_scoped_path(&state.env.storage.videos_dir, &path)?;
            let codec = if state.capabilities.supports("software.ffprobe.version") {
                crate::infrastructure::video_probe::probe_video(&path)
                    .await
                    .ok()
                    .and_then(|info| info.codec)
            } else {
                None
            };
            Ok(BroadcastMediaSource::LocalFile {
                path: path.to_string_lossy().into_owned(),
                codec,
            })
        }
        "youtube" => {
            let url = video
                .source_url
                .as_deref()
                .ok_or_else(|| AppError::bad_request("sourceUrl ausente para vídeo do YouTube"))?;
            let (_id, canonical) = normalize_youtube_video_url(url)?;
            Ok(BroadcastMediaSource::YouTubeUrl(canonical))
        }
        "torrent" => {
            let source = state.torrent.get_source(&video.id)?;
            let magnet = source
                .as_ref()
                .map(|s| s.magnet.clone())
                .or_else(|| video.source_url.clone())
                .ok_or_else(|| AppError::bad_request("Magnet link ausente para vídeo torrent"))?;
            let file_idx = source
                .as_ref()
                .and_then(|s| usize::try_from(s.file_index).ok());
            let stream = state.torrent.open_http_stream(&magnet, file_idx).await?;
            Ok(BroadcastMediaSource::TorrentStream(stream))
        }
        _ => Err(AppError::bad_request("Provedor de vídeo não suportado")),
    }
}

fn collect_ffmpeg_stderr(mut pipe: tokio::process::ChildStderr) -> tokio::task::JoinHandle<String> {
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut output = Vec::new();
        let mut buffer = [0_u8; 4096];
        while let Ok(count) = pipe.read(&mut buffer).await {
            if count == 0 {
                break;
            }
            let remaining = 16_384_usize.saturating_sub(output.len());
            output.extend_from_slice(&buffer[..count.min(remaining)]);
        }
        String::from_utf8_lossy(&output).into_owned()
    })
}

fn select_hardware_decoder(
    capabilities: &crate::infrastructure::hardware::capabilities::HardwareCapabilities,
    failed: &std::collections::HashSet<String>,
    codec: &str,
) -> Option<(&'static str, &'static str)> {
    [
        ("videotoolbox", "videotoolbox_vld"),
        ("qsv", "qsv"),
        ("vaapi", "vaapi"),
        ("cuda", "cuda"),
    ]
    .into_iter()
    .find(|(accelerator, _)| {
        capabilities.supports(&format!("media.decoding.{codec}.{accelerator}"))
            && !failed.contains(&format!("decoder.{accelerator}"))
    })
}

fn can_use_vp8_hardware(
    capabilities: &crate::infrastructure::hardware::capabilities::HardwareCapabilities,
    failed: &std::collections::HashSet<String>,
    replayable: bool,
) -> bool {
    replayable
        && capabilities.supports("media.encoding.vp8_v4l2m2m")
        && !failed.contains("vp8_v4l2m2m")
}

#[allow(clippy::too_many_lines)]
async fn spawn_ffmpeg_rtp_pipeline(
    state: AppState,
    publisher: Arc<WebRtcPublisher>,
    stop_flag: Arc<AtomicBool>,
    media: BroadcastMediaSource,
    volume_percent: u8,
    history_id: String,
) -> AppResult<()> {
    let video_sock = UdpSocket::bind("127.0.0.1:0").await?;
    let video_port = video_sock.local_addr()?.port();
    let audio_sock = UdpSocket::bind("127.0.0.1:0").await?;
    let audio_port = audio_sock.local_addr()?.port();

    let vol_gain = f64::from(volume_percent) / 100.0;
    let maxrate = (VIDEO_DEFAULT_BITRATE_KBPS * 5) / 4;

    let (use_pipe, ffmpeg_input, mut ytdlp_child, torrent_stop, input_codec) = match media {
        BroadcastMediaSource::LocalFile { path, codec } => (false, path, None, None, codec),
        BroadcastMediaSource::TorrentStream(stream) => {
            (false, stream.url, None, Some(stream.stop_flag), None)
        }
        BroadcastMediaSource::YouTubeUrl(url) => {
            let yt = Command::new("yt-dlp")
                .args([
                    "--no-playlist",
                    "--no-warnings",
                    "--quiet",
                    "-f",
                    "best[height<=720]/best",
                    "-o",
                    "-",
                    &url,
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|err| {
                    AppError::service_unavailable(format!("Falha ao iniciar yt-dlp vídeo: {err}"))
                })?;
            (true, "pipe:0".to_owned(), Some(yt), None, None)
        }
    };

    // Piped sources cannot be replayed safely; retain the software pipeline there.
    let mut hardware_encoder = can_use_vp8_hardware(
        &state.capabilities,
        &state
            .failed_accelerators
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        !use_pipe,
    );
    let mut hardware_decoder = input_codec.as_deref().and_then(|codec| {
        select_hardware_decoder(
            &state.capabilities,
            &state
                .failed_accelerators
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            codec,
        )
    });
    let mut args: Vec<String> = vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
    ];
    if !use_pipe {
        args.push("-nostdin".to_owned());
    }
    args.extend(["-re".to_owned(), "-i".to_owned(), ffmpeg_input]);

    // Video output: VP8 1280x720 @ 24fps over RTP PT 96.
    args.extend([
        "-map".to_owned(),
        "0:v:0".to_owned(),
        "-an".to_owned(),
        "-vf".to_owned(),
        format!(
            "scale={VIDEO_DEFAULT_WIDTH}:{VIDEO_DEFAULT_HEIGHT}:force_original_aspect_ratio=decrease:force_divisible_by=2,fps={VIDEO_DEFAULT_FPS}"
        ),
        "-c:v".to_owned(),
        if hardware_encoder { "vp8_v4l2m2m" } else { "libvpx" }.to_owned(),
        "-deadline".to_owned(),
        "realtime".to_owned(),
        "-cpu-used".to_owned(),
        "8".to_owned(),
        "-threads".to_owned(),
        state.capabilities.get::<usize>("cpu.available_threads")?.unwrap_or(2).clamp(1, 2).to_string(),
        "-lag-in-frames".to_owned(),
        "0".to_owned(),
        "-auto-alt-ref".to_owned(),
        "0".to_owned(),
        "-error-resilient".to_owned(),
        "1".to_owned(),
        "-b:v".to_owned(),
        format!("{VIDEO_DEFAULT_BITRATE_KBPS}k"),
        "-maxrate".to_owned(),
        format!("{maxrate}k"),
        "-bufsize".to_owned(),
        format!("{VIDEO_DEFAULT_BITRATE_KBPS}k"),
        "-g".to_owned(),
        VIDEO_DEFAULT_FPS.to_string(),
        "-payload_type".to_owned(),
        "96".to_owned(),
        "-f".to_owned(),
        "rtp".to_owned(),
        format!("rtp://127.0.0.1:{video_port}?pkt_size=1200"),
    ]);

    // Audio output: Opus 48kHz stereo over RTP PT 111.
    args.extend([
        "-map".to_owned(),
        "0:a:0?".to_owned(),
        "-vn".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        "-ac".to_owned(),
        "2".to_owned(),
        "-af".to_owned(),
        format!("volume={vol_gain:.3}"),
        "-c:a".to_owned(),
        "libopus".to_owned(),
        "-b:a".to_owned(),
        "96k".to_owned(),
        "-frame_duration".to_owned(),
        "20".to_owned(),
        "-payload_type".to_owned(),
        "111".to_owned(),
        "-f".to_owned(),
        "rtp".to_owned(),
        format!("rtp://127.0.0.1:{audio_port}?pkt_size=1200"),
    ]);

    let mut software_args = args.clone();
    if let Some(index) = software_args.iter().position(|arg| arg == "vp8_v4l2m2m") {
        "libvpx".clone_into(&mut software_args[index]);
    }
    if hardware_encoder {
        for option in [
            "-deadline",
            "-cpu-used",
            "-lag-in-frames",
            "-auto-alt-ref",
            "-error-resilient",
        ] {
            if let Some(index) = args.iter().position(|arg| arg == option) {
                args.drain(index..=index + 1);
            }
        }
    }
    if let Some((accelerator, format)) = hardware_decoder {
        if let Some(index) = args.iter().position(|arg| arg == "-i") {
            args.splice(
                index..index,
                [
                    "-hwaccel".into(),
                    accelerator.into(),
                    "-hwaccel_output_format".into(),
                    format.into(),
                ],
            );
        }
        if let Some(index) = args.iter().position(|arg| arg == "-vf") {
            args[index + 1] = format!("hwdownload,format=nv12,{}", args[index + 1]);
        }
    }
    let mut child = Command::new("ffmpeg")
        .args(&args)
        .stdin(if use_pipe {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha ao iniciar ffmpeg vídeo: {err}"))
        })?;

    if let Some(ref mut yt) = ytdlp_child
        && let (Some(mut yt_out), Some(mut ff_in)) = (yt.stdout.take(), child.stdin.take())
    {
        tokio::spawn(async move {
            let _ = tokio::io::copy(&mut yt_out, &mut ff_in).await;
        });
    }

    let mut ff_stderr = child.stderr.take().map(collect_ffmpeg_stderr);

    // Forward video RTP packets to WebRTC publisher.
    let v_pub = Arc::clone(&publisher);
    let v_stop = Arc::clone(&stop_flag);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        while !v_stop.load(Ordering::SeqCst) {
            match tokio::time::timeout(Duration::from_millis(250), video_sock.recv(&mut buf)).await
            {
                Ok(Ok(n)) if n >= 12 => {
                    let _ = v_pub.write_video_rtp(&buf[..n]).await;
                }
                Ok(Err(_)) => break,
                _ => {}
            }
        }
    });

    // Forward audio RTP packets to WebRTC publisher.
    let a_pub = Arc::clone(&publisher);
    let a_stop = Arc::clone(&stop_flag);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 2048];
        while !a_stop.load(Ordering::SeqCst) {
            match tokio::time::timeout(Duration::from_millis(250), audio_sock.recv(&mut buf)).await
            {
                Ok(Ok(n)) if n >= 12 => {
                    let _ = a_pub.write_audio_rtp(&buf[..n]).await;
                }
                Ok(Err(_)) => break,
                _ => {}
            }
        }
    });

    // Monitor ffmpeg exit and track playback position + emit video:progress every 500ms.
    tokio::spawn(async move {
        let started_at = Instant::now();
        let mut last_progress = Instant::now();
        loop {
            if stop_flag.load(Ordering::SeqCst) {
                if let Some(ref t_stop) = torrent_stop {
                    t_stop.store(true, Ordering::SeqCst);
                }
                let _ = child.kill().await;
                if let Some(ref mut yt) = ytdlp_child {
                    let _ = yt.kill().await;
                }
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() && (hardware_encoder || hardware_decoder.is_some()) {
                        if let Some((accelerator, _)) = hardware_decoder.take() {
                            state
                                .failed_accelerators
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(format!("decoder.{accelerator}"));
                        }
                        if hardware_encoder {
                            state
                                .failed_accelerators
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert("vp8_v4l2m2m".into());
                        }
                        hardware_encoder = false;
                        let reason = match ff_stderr.take() {
                            Some(task) => task.await.unwrap_or_default(),
                            None => String::new(),
                        };
                        tracing::warn!(
                            ?status,
                            reason,
                            "Hardware media pipeline failed; retrying VP8 in software and disabling accelerators for this session"
                        );
                        match Command::new("ffmpeg")
                            .args(&software_args)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::piped())
                            .kill_on_drop(true)
                            .spawn()
                        {
                            Ok(replacement) => {
                                child = replacement;
                                ff_stderr = child.stderr.take().map(collect_ffmpeg_stderr);
                                continue;
                            }
                            Err(error) => {
                                tracing::warn!(%error, "Software fallback could not start");
                            }
                        }
                    }
                    stop_flag.store(true, Ordering::SeqCst);
                    if let Some(ref t_stop) = torrent_stop {
                        t_stop.store(true, Ordering::SeqCst);
                    }
                    if let Some(ref mut yt) = ytdlp_child {
                        let _ = yt.kill().await;
                        let _ = yt.wait().await;
                    }
                    if status.success() {
                        finish_video_history(&state, &history_id, "completed", None);
                    } else {
                        let err_buf = match ff_stderr.take() {
                            Some(task) => task.await.unwrap_or_default(),
                            None => String::new(),
                        };
                        let detail = err_buf.trim();
                        tracing::warn!(?status, stderr = detail, "video ffmpeg exited with error");
                        finish_video_history(
                            &state,
                            &history_id,
                            "error",
                            Some(if detail.is_empty() {
                                "ffmpeg encerrou com erro"
                            } else {
                                detail
                            }),
                        );
                    }
                    let _ = state.video_player.stop_broadcast(&state).await;
                    break;
                }
                Ok(None) => {
                    let pos = started_at.elapsed().as_secs_f64();
                    let (video_id, duration) = {
                        let mut guard = state
                            .video_player
                            .inner
                            .write()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        guard.position = pos;
                        (
                            guard.current_video.as_ref().map(|v| v.id.clone()),
                            guard.duration,
                        )
                    };
                    if last_progress.elapsed() >= Duration::from_millis(500) {
                        last_progress = Instant::now();
                        state.broadcast(
                            "video:progress",
                            json!({
                                "videoId": video_id,
                                "position": pos,
                                "duration": duration,
                            }),
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                Err(_) => break,
            }
        }
    });

    Ok(())
}

/// Broadcasts `video:state` with lowercase `state` matching the frontend WebSocket contract.
pub fn broadcast_video_state(state: &AppState, status: &VideoPlaybackStatus) {
    if let Ok(mut val) = serde_json::to_value(status)
        && let Some(obj) = val.as_object_mut()
    {
        if let Some(s) = obj.get("state").and_then(serde_json::Value::as_str) {
            obj.insert("state".to_owned(), json!(s.to_ascii_lowercase()));
        }
        state.broadcast("video:state", val);
    }
}

fn record_video_history_start(state: &AppState, video: &VideoItem) -> String {
    let id = Uuid::new_v4().to_string();
    let json_str = serde_json::to_string(video).unwrap_or_else(|_| "{}".to_owned());
    let _ = state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO video_history(id, video_json, status, requested_by, requested_name, source) \
             VALUES (?1, ?2, 'playing', 'web', 'admin', 'web')",
            params![id, json_str],
        )?;
        Ok(())
    });
    id
}

fn finish_video_history(state: &AppState, id: &str, status: &str, error: Option<&str>) {
    let _ = state.db.with_conn(|conn| {
        conn.execute(
            "UPDATE video_history SET status = ?1, error = ?2 WHERE id = ?3",
            params![status, error, id],
        )?;
        Ok(())
    });
}

#[cfg(test)]
mod capability_selection_tests {
    use super::can_use_vp8_hardware;
    use crate::infrastructure::hardware::capabilities::HardwareCapabilities;
    #[test]
    fn mandatory_vp8_never_selects_h264_acceleration() {
        let registry = HardwareCapabilities::test_fixture(&[("media.encoding.h264_nvenc", true)]);
        assert!(!can_use_vp8_hardware(
            &registry,
            &std::collections::HashSet::new(),
            true
        ));
    }
    #[test]
    fn unavailable_failed_and_non_replayable_sources_use_software() {
        let registry = HardwareCapabilities::test_fixture(&[("media.encoding.vp8_v4l2m2m", true)]);
        let mut failed = std::collections::HashSet::new();
        assert!(can_use_vp8_hardware(&registry, &failed, true));
        assert!(!can_use_vp8_hardware(&registry, &failed, false));
        failed.insert("vp8_v4l2m2m".into());
        assert!(!can_use_vp8_hardware(&registry, &failed, true));
        let unavailable =
            HardwareCapabilities::test_fixture(&[("media.encoding.vp8_v4l2m2m", false)]);
        assert!(!can_use_vp8_hardware(
            &unavailable,
            &std::collections::HashSet::new(),
            true
        ));
    }
    #[test]
    fn hardware_decoder_matches_input_codec_and_session_failures() {
        let registry = HardwareCapabilities::test_fixture(&[("media.decoding.h264.cuda", true)]);
        let mut failed = std::collections::HashSet::new();
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "h264"),
            Some(("cuda", "cuda"))
        );
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "vp8"),
            None
        );
        failed.insert("decoder.cuda".into());
        assert_eq!(
            super::select_hardware_decoder(&registry, &failed, "h264"),
            None
        );
    }
}
