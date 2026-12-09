//! One command owner controls `FFmpeg` segments while keeping WebRTC tracks alive.
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio::process::{Child, Command};
use tokio::sync::{Notify, mpsc, oneshot};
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
use crate::domain::audio::{clock::AudioFrameClock, pcm::apply_pcm_volume};
use crate::infrastructure::teamspeak::webrtc_publisher::WebRtcPublisher;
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
    stop: Arc<AtomicBool>,
    media: BroadcastMediaSource,
    history: String,
) -> AppResult<PipelineHandle> {
    let (tx, rx) = mpsc::channel(32);
    let volume = Arc::new(AtomicU8::new(state.video_player.status().volume));
    let position = Arc::new(AtomicU64::new(0_f64.to_bits()));
    let mut runtime = Runtime {
        state,
        publisher,
        stop,
        media,
        history,
        volume,
        position,
        offset: 0.0,
        segment: None,
        continuity: Arc::new(Mutex::new(VideoRtpContinuity::new(VIDEO_DEFAULT_FPS))),
    };
    runtime.launch().await?;
    tokio::spawn(async move {
        runtime.run(rx).await;
    });
    Ok(PipelineHandle { tx })
}

struct Runtime {
    state: AppState,
    publisher: Arc<WebRtcPublisher>,
    stop: Arc<AtomicBool>,
    media: BroadcastMediaSource,
    history: String,
    volume: Arc<AtomicU8>,
    position: Arc<AtomicU64>,
    offset: f64,
    segment: Option<Segment>,
    continuity: Arc<Mutex<VideoRtpContinuity>>,
}
impl Runtime {
    async fn launch(&mut self) -> AppResult<()> {
        self.continuity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .segment();
        self.segment = Some(Segment::start(self).await?);
        Ok(())
    }
    async fn close_segment(&mut self) {
        if let Some(mut segment) = self.segment.take() {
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
    async fn run(&mut self, mut rx: mpsc::Receiver<Request>) {
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_progress = Instant::now();
        let error = loop {
            tokio::select! {biased;
                request=rx.recv()=>{
                    let Some(request)=request else {break None;};
                    if let Err(error)=self.validate(request.command) {let _=request.reply.send(Err(error));continue;}
                    if let Control::Seek(position)=request.command
                        && self.state.video_player.status().duration==Some(position) {
                        self.close_segment().await;
                        self.state.video_player.pipeline_finished(&self.state,&self.stop,&self.history,None).await;
                        let _=request.reply.send(Ok(()));
                        break None;
                    }
                    let result=self.apply(request.command).await;
                    let failure=result.as_ref().err().map(ToString::to_string);
                    let _=request.reply.send(result);
                    if matches!(request.command,Control::Stop) || failure.is_some() {break failure;}
                }
                _=tick.tick()=>{
                    if self.stop.load(Ordering::SeqCst) {break None;}
                    self.state.video_player.progress(f64::from_bits(self.position.load(Ordering::SeqCst)));
                    if last_progress.elapsed()>=Duration::from_millis(500) {
                        last_progress=Instant::now();
                        let status=self.state.video_player.status();
                        let video_id = status.current_video.as_ref().map(|v| v.id.as_str());
                        self.state.broadcast("video:progress",serde_json::json!({"videoId":video_id,"position":status.position,"duration":status.duration}));
                        if let BroadcastMediaSource::TorrentStream(ref stream) = self.media {
                            let metrics = stream.metrics();
                            self.state.video_player.update_torrent_metrics(Some(metrics.clone()));
                            if let Some(vid) = video_id {
                                broadcast_torrent_metrics(&self.state, vid, &metrics);
                            }
                        }
                    }
                    if let Some(segment)=self.segment.as_mut() {
                        match segment.outcome() {
                            Ok(SegmentOutcome::Completed)=>break None,
                            Ok(SegmentOutcome::Failed(reason))=>{
                                if segment.hardware {
                                    segment.disable_failed_hardware(&self.state);
                                    tracing::warn!(%reason,"Hardware video pipeline failed; retrying in software");
                                    self.offset=f64::from_bits(self.position.load(Ordering::SeqCst));
                                    self.close_segment().await;
                                    if let Err(error)=self.launch().await {break Some(error.to_string());}
                                } else {break Some(reason);}
                            }
                            Err(error)=>break Some(error.to_string()),
                            _=>{}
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
}

enum SegmentOutcome {
    Running,
    Completed,
    Failed(String),
}

struct Segment {
    source: Child,
    audio: Child,
    downloader: Option<Child>,
    tasks: Vec<JoinHandle<()>>,
    pcm_task: JoinHandle<()>,
    stopped: Arc<AtomicBool>,
    errors: Arc<Mutex<String>>,
    hardware: bool,
    hardware_encoder: bool,
    hardware_decoder: Option<&'static str>,
}
impl Drop for Segment {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.pcm_task.abort();
        for task in &self.tasks {
            task.abort();
        }
    }
}
impl Segment {
    async fn start(runtime: &Runtime) -> AppResult<Self> {
        let video_sock = UdpSocket::bind("127.0.0.1:0").await?;
        let audio_sock = UdpSocket::bind("127.0.0.1:0").await?;
        let video_port = video_sock.local_addr()?.port();
        let audio_port = audio_sock.local_addr()?.port();
        let (input, codec, piped) = match &runtime.media {
            BroadcastMediaSource::LocalFile { path, codec } => {
                (path.as_str(), codec.as_deref(), false)
            }
            BroadcastMediaSource::TorrentStream(stream) => (stream.url.as_str(), None, false),
            BroadcastMediaSource::YouTubeUrl(_) => ("pipe:0", None, true),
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
        let args = source_args(
            &runtime.state,
            input,
            piped,
            runtime.offset,
            video_port,
            hardware_encoder,
            decoder,
        )?;
        let mut audio = spawn_audio_encoder(audio_port)?;
        let mut source = Command::new("ffmpeg")
            .args(args)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| {
                AppError::service_unavailable(format!(
                    "Falha ao iniciar processo de mídia: {error}"
                ))
            })?;
        let errors = Arc::new(Mutex::new(String::new()));
        let stopped = Arc::new(AtomicBool::new(false));
        let mut tasks = Vec::new();
        if let Some(stderr) = source.stderr.take() {
            tasks.push(drain_errors(stderr, Arc::clone(&errors)));
        }
        if let Some(stderr) = audio.stderr.take() {
            tasks.push(drain_errors(stderr, Arc::clone(&errors)));
        }
        let downloader = start_downloader(&runtime.media, &mut source, &errors, &mut tasks)?;
        let clock = Arc::new(VideoClock::default());
        tasks.push(forward_video(
            video_sock,
            runtime,
            Arc::clone(&stopped),
            Arc::clone(&clock),
        ));
        tasks.push(forward_audio(audio_sock, runtime, Arc::clone(&stopped)));
        let pcm = source
            .stdout
            .take()
            .ok_or_else(|| AppError::internal("PCM indisponível"))?;
        let input = audio
            .stdin
            .take()
            .ok_or_else(|| AppError::internal("Encoder Opus indisponível"))?;
        let pcm_task = transmit_pcm(
            pcm,
            input,
            Arc::clone(&runtime.volume),
            clock,
            Arc::clone(&errors),
        );
        Ok(Self {
            source,
            audio,
            downloader,
            tasks,
            pcm_task,
            stopped,
            errors,
            hardware: hardware_encoder || decoder.is_some(),
            hardware_encoder,
            hardware_decoder: decoder.map(|d| d.0),
        })
    }
    fn outcome(&mut self) -> AppResult<SegmentOutcome> {
        if let Some(status) = self.source.try_wait()? {
            if !status.success() {
                return Ok(SegmentOutcome::Failed(self.error("FFmpeg vídeo falhou")));
            }
            if self.pcm_task.is_finished()
                && let Some(status) = self.audio.try_wait()?
            {
                return Ok(if status.success() {
                    SegmentOutcome::Completed
                } else {
                    SegmentOutcome::Failed(self.error("FFmpeg Opus falhou"))
                });
            }
        }
        if let Some(status) = self.audio.try_wait()?
            && !status.success()
        {
            return Ok(SegmentOutcome::Failed(self.error("Encoder Opus encerrou")));
        }
        Ok(SegmentOutcome::Running)
    }
    fn error(&self, fallback: &str) -> String {
        let errors = self
            .errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if errors.is_empty() {
            fallback.into()
        } else {
            errors.clone()
        }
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
    async fn close(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.pcm_task.abort();
        for task in &self.tasks {
            task.abort();
        }
        let _ = self.source.kill().await;
        let _ = self.source.wait().await;
        let _ = self.audio.kill().await;
        let _ = self.audio.wait().await;
        if let Some(child) = &mut self.downloader {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        let _ = (&mut self.pcm_task).await;
        for task in &mut self.tasks {
            let _ = task.await;
        }
    }
}

fn start_downloader(
    media: &BroadcastMediaSource,
    source: &mut Child,
    errors: &Arc<Mutex<String>>,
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
        if let (Some(mut input), Some(mut output)) = (downloader.stdout.take(), source.stdin.take())
        {
            tasks.push(tokio::spawn(async move {
                let _ = tokio::io::copy(&mut input, &mut output).await;
            }));
        }
        if let Some(stderr) = downloader.stderr.take() {
            tasks.push(drain_errors(stderr, Arc::clone(errors)));
        }
        Some(downloader)
    } else {
        None
    };
    Ok(downloader)
}

fn spawn_audio_encoder(port: u16) -> AppResult<Child> {
    Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            "pipe:0",
            "-c:a",
            "libopus",
            "-threads",
            "1",
            "-b:a",
            "96k",
            "-vbr",
            "off",
            "-frame_duration",
            "20",
            "-application",
            "audio",
            "-payload_type",
            "111",
            "-flush_packets",
            "1",
            "-f",
            "rtp",
        ])
        .arg(format!("rtp://127.0.0.1:{port}?pkt_size=1200"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            AppError::service_unavailable(format!("Falha ao iniciar FFmpeg Opus: {error}"))
        })
}

#[derive(Default)]
struct VideoClock {
    first: Mutex<Option<Instant>>,
    ready: Notify,
}
impl VideoClock {
    fn start(&self) -> Instant {
        let start = *self
            .first
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(Instant::now);
        self.ready.notify_one();
        start
    }
    async fn wait(&self) {
        loop {
            let ready = self.ready.notified();
            if self
                .first
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some()
            {
                return;
            }
            ready.await;
        }
    }
}

fn transmit_pcm(
    mut pcm: tokio::process::ChildStdout,
    mut encoder: tokio::process::ChildStdin,
    volume: Arc<AtomicU8>,
    video: Arc<VideoClock>,
    errors: Arc<Mutex<String>>,
) -> JoinHandle<()> {
    // Continuously drain FFmpeg's stdout PCM pipe into a bounded async queue (~10 s = 512 × 20 ms)
    // so FFmpeg never blocks on a full OS pipe buffer while encoding the first VP8 video keyframe
    // (which would otherwise deadlock against `video.wait().await`).
    let (tx, mut rx) = mpsc::channel::<[u8; 3840]>(512);
    let reader_errors = Arc::clone(&errors);
    let reader = tokio::spawn(async move {
        loop {
            let mut frame = [0_u8; 3840];
            let mut filled = 0;
            while filled < frame.len() {
                match pcm.read(&mut frame[filled..]).await {
                    Ok(0) => break,
                    Ok(count) => filled += count,
                    Err(error) => {
                        append_error(&reader_errors, &error.to_string());
                        return;
                    }
                }
            }
            if filled == 0 {
                break;
            }
            if tx.send(frame).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        let mut clock = AudioFrameClock::new();
        while let Some(frame) = rx.recv().await {
            video.wait().await;
            clock.wait().await;
            if let Err(error) = encoder
                .write_all(&apply_pcm_volume(&frame, volume.load(Ordering::SeqCst)))
                .await
            {
                append_error(&errors, &error.to_string());
                break;
            }
        }
        reader.abort();
        let _ = encoder.shutdown().await;
    })
}

fn forward_video(
    socket: UdpSocket,
    runtime: &Runtime,
    stopped: Arc<AtomicBool>,
    clock: Arc<VideoClock>,
) -> JoinHandle<()> {
    let publisher = Arc::clone(&runtime.publisher);
    let continuity = Arc::clone(&runtime.continuity);
    let position = Arc::clone(&runtime.position);
    let offset = runtime.offset;
    tokio::spawn(async move {
        let mut buffer = [0_u8; 2048];
        let mut first = None;
        while !stopped.load(Ordering::SeqCst) {
            let Ok(count) = socket.recv(&mut buffer).await else {
                break;
            };
            if count < 12 {
                continue;
            }
            let timestamp = u32::from_be_bytes(buffer[4..8].try_into().expect("RTP timestamp"));
            if first.is_none() {
                tracing::info!("video pipeline receiving live VP8 RTP packets");
            }
            let base = *first.get_or_insert(timestamp);
            let elapsed =
                Duration::from_secs_f64(f64::from(timestamp.wrapping_sub(base)) / 90_000.0);
            tokio::time::sleep_until((clock.start() + elapsed).into()).await;
            let packet = continuity
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .rewrite_packet(RtpTrackKind::Video, &buffer[..count]);
            if packet.is_empty() {
                continue;
            }
            if publisher.write_video_rtp(&packet).await.is_err() {
                break;
            }
            position.store((offset + elapsed.as_secs_f64()).to_bits(), Ordering::SeqCst);
        }
    })
}
fn forward_audio(socket: UdpSocket, runtime: &Runtime, stopped: Arc<AtomicBool>) -> JoinHandle<()> {
    let publisher = Arc::clone(&runtime.publisher);
    let continuity = Arc::clone(&runtime.continuity);
    tokio::spawn(async move {
        let mut buffer = [0_u8; 2048];
        let mut logged_first = false;
        while !stopped.load(Ordering::SeqCst) {
            let Ok(count) = socket.recv(&mut buffer).await else {
                break;
            };
            if count < 12 {
                continue;
            }
            if !logged_first {
                logged_first = true;
                tracing::info!("video pipeline receiving live Opus RTP packets");
            }
            let packet = continuity
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .rewrite_packet(RtpTrackKind::Audio, &buffer[..count]);
            if packet.is_empty() {
                continue;
            }
            if publisher.write_audio_rtp(&packet).await.is_err() {
                break;
            }
        }
    })
}
fn append_error(errors: &Mutex<String>, message: &str) {
    let mut errors = errors
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let remaining = 16_384_usize.saturating_sub(errors.len());
    errors.extend(message.chars().take(remaining / 4));
}
fn drain_errors(
    mut pipe: tokio::process::ChildStderr,
    errors: Arc<Mutex<String>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buffer = [0_u8; 4096];
        while let Ok(count) = pipe.read(&mut buffer).await {
            if count == 0 {
                break;
            }
            append_error(&errors, &String::from_utf8_lossy(&buffer[..count]));
        }
    })
}

fn source_args(
    state: &AppState,
    input: &str,
    piped: bool,
    position: f64,
    port: u16,
    hardware_encoder: bool,
    decoder: Option<(&str, &str)>,
) -> AppResult<Vec<String>> {
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-filter_threads".into(),
        "1".into(),
    ];
    if !piped {
        args.push("-nostdin".into());
    }
    if !piped || position == 0.0 {
        args.push("-re".into());
    }
    if !piped && position > 0.0 {
        args.extend(["-ss".into(), position.to_string()]);
    }
    args.extend(["-i".into(), input.into()]);
    if piped && position > 0.0 {
        args.extend(["-ss".into(), position.to_string()]);
    }
    args.extend(video_output_args(state, port, hardware_encoder)?);
    if piped && position > 0.0 {
        args.extend(["-ss".into(), position.to_string()]);
    }
    args.extend(
        [
            "-map",
            "0:a:0?",
            "-vn",
            "-ac",
            "2",
            "-ar",
            "48000",
            "-af",
            "aresample=async=1:first_pts=0",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ]
        .map(str::to_owned),
    );
    if let Some((accelerator, format)) = decoder {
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
    Ok(args)
}
fn video_output_args(state: &AppState, port: u16, hardware: bool) -> AppResult<Vec<String>> {
    let filter = format!(
        "scale={VIDEO_DEFAULT_WIDTH}:{VIDEO_DEFAULT_HEIGHT}:force_original_aspect_ratio=decrease:force_divisible_by=2,fps={VIDEO_DEFAULT_FPS}"
    );
    let threads = state
        .capabilities
        .get::<usize>("cpu.available_threads")?
        .unwrap_or(2)
        .clamp(1, 2)
        .to_string();
    let bitrate = format!("{VIDEO_DEFAULT_BITRATE_KBPS}k");
    let maxrate = format!("{}k", VIDEO_DEFAULT_BITRATE_KBPS * 5 / 4);
    let fps = VIDEO_DEFAULT_FPS.to_string();
    let target = format!("rtp://127.0.0.1:{port}?pkt_size=1200");
    let encoder = if hardware { "vp8_v4l2m2m" } else { "libvpx" };
    let mut args: Vec<_> = [
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        &filter,
        "-c:v",
        encoder,
        "-threads",
        &threads,
        "-b:v",
        &bitrate,
        "-maxrate",
        &maxrate,
        "-bufsize",
        &bitrate,
        "-g",
        &fps,
        "-payload_type",
        "96",
        "-f",
        "rtp",
        &target,
    ]
    .map(str::to_owned)
    .into();
    if !hardware && let Some(idx) = args.iter().position(|a| a == "-threads") {
        args.splice(
            idx..idx,
            [
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-lag-in-frames",
                "0",
                "-auto-alt-ref",
                "0",
                "-error-resilient",
                "1",
            ]
            .map(str::to_owned),
        );
    }
    Ok(args)
}
