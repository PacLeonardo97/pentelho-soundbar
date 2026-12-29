//! One command owner controls Streamforge mixed A/V segments while keeping WebRTC tracks alive.
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::adaptation::{Adaptation, REPLACEMENT_INTERVAL};
use streamforge_rs::ffmpeg::mixed_av::{
    MixedAvConfig, MixedAvInput, MixedAvOutcome, MixedAvPacket, MixedAvSession,
};
use streamforge_rs::ffmpeg::opus_stream::GainFn;
use streamforge_rs::webrtc::{adaptation::Action, feedback::FeedbackEvent};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

use super::player::{
    BroadcastMediaSource, VideoPlayerState, broadcast_torrent_metrics, can_use_vp8_hardware,
    select_hardware_decoder,
};
use super::rtp_continuity::{RtpTrackKind, VideoRtpContinuity};
use crate::app::AppState;
use crate::config::constants::{
    VIDEO_DEFAULT_BITRATE_KBPS, VIDEO_DEFAULT_FPS, VIDEO_DEFAULT_HEIGHT, VIDEO_DEFAULT_WIDTH,
};
use crate::infrastructure::media::webm_stream::LiveWebmStream;
use crate::infrastructure::media::webrtc_publisher::WebRtcPublisher;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy)]
pub(super) enum Control {
    Pause,
    Resume,
    Seek(f64),
    Volume(u8),
    Stop,
}
struct Request {
    command: Control,
    reply: oneshot::Sender<AppResult<()>>,
}
#[derive(Clone)]
pub(super) struct PipelineHandle {
    tx: mpsc::Sender<Request>,
}
impl PipelineHandle {
    pub async fn request(&self, command: Control) -> AppResult<()> {
        let (reply, result) = oneshot::channel();
        tokio::time::timeout(Duration::from_secs(10), async {
            self.tx
                .send(Request { command, reply })
                .await
                .map_err(|_| AppError::conflict("Pipeline de vídeo encerrado"))?;
            result
                .await
                .map_err(|_| AppError::service_unavailable("Pipeline de vídeo interrompido"))?
        })
        .await
        .map_err(|_| AppError::service_unavailable("Timeout ao controlar vídeo"))?
    }
    pub async fn stop(&self) -> AppResult<()> {
        self.request(Control::Stop).await
    }
}

pub(super) async fn spawn_pipeline(
    state: AppState,
    publisher: Arc<WebRtcPublisher>,
    media_stream: Arc<LiveWebmStream>,
    stop: Arc<AtomicBool>,
    media: BroadcastMediaSource,
    history: String,
) -> AppResult<PipelineHandle> {
    let (tx, rx) = mpsc::channel(32);
    let volume = Arc::new(AtomicU8::new(state.video_player.status().volume));
    let position = Arc::new(AtomicU64::new(0_f64.to_bits()));
    let feedback = publisher.subscribe_feedback()?;
    let feedback_epoch = publisher.feedback_membership().0;
    let mut runtime = Runtime {
        state,
        ffmpeg: crate::infrastructure::streamforge_media::video()?.clone(),
        publisher,
        media_stream,
        stop,
        media,
        history,
        volume,
        position,
        offset: 0.0,
        video_bitrate_kbps: VIDEO_DEFAULT_BITRATE_KBPS,
        adaptation: Adaptation::new()
            .map_err(crate::infrastructure::streamforge_media::media_error)?,
        feedback,
        feedback_epoch,
        last_replacement: Instant::now(),
        segment: None,
        continuity: Arc::new(Mutex::new(VideoRtpContinuity::new(VIDEO_DEFAULT_FPS))),
    };
    runtime.launch().await?;
    crate::infrastructure::observability::spawn_supervised_task("video-pipeline", async move {
        runtime.run(rx).await;
    });
    Ok(PipelineHandle { tx })
}

struct Runtime {
    state: AppState,
    ffmpeg: streamforge_rs::ffmpeg::Ffmpeg,
    publisher: Arc<WebRtcPublisher>,
    media_stream: Arc<LiveWebmStream>,
    stop: Arc<AtomicBool>,
    media: BroadcastMediaSource,
    history: String,
    volume: Arc<AtomicU8>,
    position: Arc<AtomicU64>,
    offset: f64,
    video_bitrate_kbps: u32,
    adaptation: Adaptation,
    feedback: broadcast::Receiver<FeedbackEvent>,
    feedback_epoch: u64,
    last_replacement: Instant,
    segment: Option<Segment>,
    continuity: Arc<Mutex<VideoRtpContinuity>>,
}
impl Runtime {
    async fn launch(&mut self) -> AppResult<()> {
        self.continuity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .segment();
        self.discard_feedback();
        self.last_replacement = Instant::now();
        self.segment = Some(Segment::start(self).await?);
        Ok(())
    }
    fn discard_feedback(&mut self) {
        // The publisher retains 64 scalar events. Never create a forwarding queue.
        for _ in 0..512 {
            if matches!(
                self.feedback.try_recv(),
                Err(broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed)
            ) {
                break;
            }
        }
    }

    async fn adapt(&mut self) -> AppResult<()> {
        let (epoch, active) = self.publisher.feedback_membership();
        if epoch != self.feedback_epoch {
            self.feedback_epoch = epoch;
            self.adaptation =
                Adaptation::new().map_err(crate::infrastructure::streamforge_media::media_error)?;
            self.discard_feedback();
            return Ok(());
        }
        if self.segment.is_none() || self.last_replacement.elapsed() < REPLACEMENT_INTERVAL {
            self.discard_feedback();
            return Ok(());
        }
        for _ in 0..64 {
            let event = match self.feedback.try_recv() {
                Ok(event) => event,
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.adaptation = Adaptation::new()
                        .map_err(crate::infrastructure::streamforge_media::media_error)?;
                    self.discard_feedback();
                    break;
                }
                Err(_) => break,
            };
            let Ok(action) = self.adaptation.observe(
                &event,
                Instant::now(),
                self.video_bitrate_kbps * 1000,
                &active,
            ) else {
                tracing::debug!(target: "soundbot::video::adaptation", "Rejected invalid video feedback observation");
                continue;
            };
            if let Some(action) = action {
                self.offset = f64::from_bits(self.position.load(Ordering::SeqCst));
                self.close_segment().await;
                if self.stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                let previous_bitrate = self.video_bitrate_kbps;
                if let Action::Bitrate(bits) = action {
                    self.video_bitrate_kbps = bits / 1000;
                }
                self.last_replacement = Instant::now();
                if let Err(error) = self.launch().await {
                    self.video_bitrate_kbps = previous_bitrate;
                    tracing::warn!(target: "soundbot::video::adaptation", %error, "Encoder adaptation failed; restoring previous configuration");
                    if !self.stop.load(Ordering::SeqCst) {
                        self.launch().await?;
                    }
                    return Ok(());
                }
                self.discard_feedback();
                let quality_events = self.adaptation.drain_quality_events();
                let dropped_events = self.adaptation.dropped_quality_events();
                for change in &quality_events {
                    tracing::info!(
                        target: "soundbot::video::adaptation",
                        previous_bitrate_bps = ?change.previous_bitrate_bps,
                        bitrate_bps = ?change.bitrate_bps,
                        reason = %change.reason,
                        dropped_events,
                        "StreamForge emitted video quality transition"
                    );
                }
                tracing::info!(
                    target: "soundbot::video::adaptation",
                    ?action,
                    bitrate_kbps = self.video_bitrate_kbps,
                    "Applied receiver-feedback encoder replacement; remote rendering unverified"
                );
                break;
            }
        }
        Ok(())
    }

    async fn close_segment(&mut self) {
        if let Some(segment) = self.segment.take() {
            segment.close().await;
        }
    }
    async fn apply(&mut self, command: Control) -> AppResult<()> {
        match command {
            Control::Volume(value) => self.volume.store(value, Ordering::SeqCst),
            Control::Pause => {
                self.offset = f64::from_bits(self.position.load(Ordering::SeqCst));
                self.close_segment().await;
                self.state.video_player.progress(self.offset);
            }
            Control::Resume => self.launch().await?,
            Control::Seek(position) => {
                self.close_segment().await;
                self.offset = position;
                self.position.store(position.to_bits(), Ordering::SeqCst);
                if self.state.video_player.status().state != VideoPlayerState::Paused {
                    self.launch().await?;
                }
            }
            Control::Stop => {
                self.stop.store(true, Ordering::SeqCst);
                self.close_segment().await;
            }
        }
        self.state.video_player.apply_control(command)
    }
    fn validate(&self, command: Control) -> AppResult<()> {
        let status = self.state.video_player.status();
        match command {
            Control::Pause if status.state != VideoPlayerState::Playing => {
                Err(AppError::conflict("Nenhum vídeo em reprodução"))
            }
            Control::Resume if status.state != VideoPlayerState::Paused => {
                Err(AppError::conflict("Nenhum vídeo pausado"))
            }
            _ => Ok(()),
        }
    }
    fn emit_progress(&self) {
        let status = self.state.video_player.status();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pos_ms = if status.position.is_finite() && status.position >= 0.0 {
            (status.position * 1000.0).round() as u64
        } else {
            0
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let dur_ms = status
            .duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| (d * 1000.0).round() as u64);
        self.state.now_playing.update_video_position(pos_ms, dur_ms);
        let video_id = status.current_video.as_ref().map(|v| v.id.as_str());
        self.state.broadcast(
            "video:progress",
            serde_json::json!({
                "videoId": video_id,
                "position": status.position,
                "duration": status.duration,
            }),
        );
        if let BroadcastMediaSource::TorrentStream(ref stream) = self.media {
            let metrics = stream.metrics();
            self.state
                .video_player
                .update_torrent_metrics(Some(metrics.clone()));
            if let Some(vid) = video_id {
                broadcast_torrent_metrics(&self.state, vid, &metrics);
            }
        }
    }

    async fn run(&mut self, mut rx: mpsc::Receiver<Request>) {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_progress = Instant::now();
        let mut feedback_tick = tokio::time::interval(Duration::from_millis(250));
        feedback_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let error = loop {
            tokio::select! {
                biased;
                request = rx.recv() => {
                    let Some(request) = request else { break None; };
                    if let Err(error) = self.validate(request.command) {
                        let _ = request.reply.send(Err(error));
                        continue;
                    }
                    if let Control::Seek(position) = request.command
                        && self.state.video_player.status().duration == Some(position)
                    {
                        self.close_segment().await;
                        self.state.video_player.pipeline_finished(&self.state, &self.stop, &self.history, None).await;
                        let _ = request.reply.send(Ok(()));
                        break None;
                    }
                    let result = self.apply(request.command).await;
                    let failure = result.as_ref().err().map(ToString::to_string);
                    let _ = request.reply.send(result);
                    if matches!(request.command, Control::Stop) || failure.is_some() {
                        break failure;
                    }
                }
                _ = feedback_tick.tick() => {
                    if self.stop.load(Ordering::SeqCst) { break None; }
                    if let Err(error) = self.adapt().await { break Some(error.to_string()); }
                }
                packet = async {
                    match self.segment.as_mut() {
                        Some(seg) => seg.session.recv_packet().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(pkt) = packet {
                        self.publish_packet(pkt).await;
                    }
                }
                _ = tick.tick() => {
                    if self.stop.load(Ordering::SeqCst) { break None; }
                    self.state.video_player.progress(f64::from_bits(self.position.load(Ordering::SeqCst)));
                    if last_progress.elapsed() >= Duration::from_millis(500) {
                        last_progress = Instant::now();
                        self.emit_progress();
                    }
                    if let Some(segment) = self.segment.as_mut() {
                        match segment.outcome() {
                            Ok(MixedAvOutcome::Completed) => break None,
                            Ok(MixedAvOutcome::Failed(reason)) => {
                                if segment.hardware {
                                    segment.disable_failed_hardware(&self.state);
                                    tracing::warn!(%reason, "Hardware video pipeline failed; retrying in software");
                                    self.offset = f64::from_bits(self.position.load(Ordering::SeqCst));
                                    self.close_segment().await;
                                    if let Err(error) = self.launch().await {
                                        break Some(error.to_string());
                                    }
                                } else {
                                    break Some(reason);
                                }
                            }
                            Err(error) => break Some(error.to_string()),
                            Ok(MixedAvOutcome::Running) => {}
                        }
                    }
                }
            }
        };
        self.close_segment().await;
        if let BroadcastMediaSource::TorrentStream(stream) = &self.media {
            stream.shutdown().await;
        }
        drop(rx);
        self.state
            .video_player
            .pipeline_finished(&self.state, &self.stop, &self.history, error)
            .await;
    }

    async fn publish_packet(&self, packet: MixedAvPacket) {
        match packet {
            MixedAvPacket::Video { bytes, elapsed } => {
                let rewritten = self
                    .continuity
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .rewrite_packet(RtpTrackKind::Video, &bytes);
                if !rewritten.is_empty() {
                    self.media_stream.push_video_rtp(&rewritten);
                    if self.publisher.write_video_rtp(&rewritten).await.is_ok() {
                        self.position.store(
                            (self.offset + elapsed.as_secs_f64()).to_bits(),
                            Ordering::SeqCst,
                        );
                    }
                }
            }
            MixedAvPacket::Audio { bytes } => {
                let rewritten = self
                    .continuity
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .rewrite_packet(RtpTrackKind::Audio, &bytes);
                if !rewritten.is_empty() {
                    self.media_stream.push_audio_rtp(&rewritten);
                    let _ = self.publisher.write_audio_rtp(&rewritten).await;
                }
            }
        }
    }
}

struct Segment {
    session: MixedAvSession,
    downloader: Option<Child>,
    downloader_tasks: Vec<JoinHandle<()>>,
    hardware: bool,
    hardware_encoder: bool,
    hardware_decoder: Option<&'static str>,
}

impl Drop for Segment {
    fn drop(&mut self) {
        for task in &self.downloader_tasks {
            task.abort();
        }
    }
}

impl Segment {
    async fn start(runtime: &Runtime) -> AppResult<Self> {
        let (input, codec, piped) = match &runtime.media {
            BroadcastMediaSource::LocalFile { path, codec } => (
                MixedAvInput::LocalFile(PathBuf::from(path)),
                codec.as_deref(),
                false,
            ),
            BroadcastMediaSource::TorrentStream(stream) => {
                (MixedAvInput::Bridge(stream.bridge_endpoint()), None, false)
            }
            BroadcastMediaSource::YouTubeUrl(_) => (MixedAvInput::Pipe, None, true),
        };

        let failed = runtime
            .state
            .failed_accelerators
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let hardware_encoder = can_use_vp8_hardware(&runtime.state.capabilities, &failed, !piped);
        let decoder = codec
            .and_then(|codec| select_hardware_decoder(&runtime.state.capabilities, &failed, codec));
        let threads = u16::try_from(
            runtime
                .state
                .capabilities
                .get::<usize>("cpu.available_threads")?
                .unwrap_or(2)
                .clamp(1, 2),
        )
        .unwrap_or(2);

        let config = MixedAvConfig {
            width: VIDEO_DEFAULT_WIDTH,
            height: VIDEO_DEFAULT_HEIGHT,
            fps: VIDEO_DEFAULT_FPS,
            video_bitrate_kbps: runtime.video_bitrate_kbps,
            audio_bitrate_kbps: 96,
            threads,
            seek_secs: runtime.offset,
            hardware_encoder: hardware_encoder.then(|| "vp8_v4l2m2m".to_owned()),
            hardware_decoder: decoder.map(|(acc, fmt)| (acc.to_owned(), fmt.to_owned())),
        };

        let volume_ref = Arc::clone(&runtime.volume);
        let gain: GainFn =
            Arc::new(move || f32::from(volume_ref.load(Ordering::SeqCst).min(100)) / 100.0);

        let mut session = runtime
            .ffmpeg
            .spawn_mixed_av_rtp(input, config, gain)
            .await
            .map_err(crate::infrastructure::streamforge_media::media_error)?;

        let mut downloader_tasks = Vec::new();
        let downloader = match start_downloader(&runtime.media, &mut session, &mut downloader_tasks)
        {
            Ok(downloader) => downloader,
            Err(error) => {
                session.shutdown().await;
                return Err(error);
            }
        };

        Ok(Self {
            session,
            downloader,
            downloader_tasks,
            hardware: hardware_encoder || decoder.is_some(),
            hardware_encoder,
            hardware_decoder: decoder.map(|d| d.0),
        })
    }

    fn outcome(&mut self) -> AppResult<MixedAvOutcome> {
        self.session
            .try_outcome()
            .map_err(crate::infrastructure::streamforge_media::media_error)
    }

    fn disable_failed_hardware(&self, state: &AppState) {
        let mut failed = state
            .failed_accelerators
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.hardware_encoder {
            failed.insert("vp8_v4l2m2m".into());
        }
        if let Some(decoder) = self.hardware_decoder {
            failed.insert(format!("decoder.{decoder}"));
        }
    }

    async fn close(mut self) {
        for task in &self.downloader_tasks {
            task.abort();
        }
        if let Some(child) = &mut self.downloader {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        for task in &mut self.downloader_tasks {
            let _ = task.await;
        }
        self.session.shutdown().await;
    }
}

fn start_downloader(
    media: &BroadcastMediaSource,
    session: &mut MixedAvSession,
    tasks: &mut Vec<JoinHandle<()>>,
) -> AppResult<Option<Child>> {
    let downloader = if let BroadcastMediaSource::YouTubeUrl(url) = media {
        let mut downloader = Command::new("yt-dlp")
            .args([
                "--no-playlist",
                "--no-warnings",
                "--quiet",
                "-f",
                "best[height<=720]/best",
                "-o",
                "-",
                url,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                AppError::service_unavailable(format!(
                    "Falha ao iniciar processo de mídia: {error}"
                ))
            })?;
        if let (Some(mut input), Some(mut output)) =
            (downloader.stdout.take(), session.take_stdin())
        {
            tasks.push(tokio::spawn(async move {
                let _ = tokio::io::copy(&mut input, &mut output).await;
            }));
        }
        if let Some(mut stderr) = downloader.stderr.take() {
            tasks.push(tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                }
            }));
        }
        Some(downloader)
    } else {
        None
    };
    Ok(downloader)
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;
