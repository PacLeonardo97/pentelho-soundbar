//! Opus transmission, pacing and playback progress delegated to Streamforge.
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use streamforge_rs::CancellationToken;
use streamforge_rs::ffmpeg::ogg_opus::Packet;
use streamforge_rs::ffmpeg::opus_stream::{Config as OpusStreamConfig, FrameDuration};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::mpsc;

use super::{
    AppError, AppResult, AppState, Arc, AudioFrameClock, Command, Duration, Instant, Ordering,
    ResolvedAudio, Stdio, json,
};

/// Adapts a bounded byte-chunk `mpsc::Receiver<Vec<u8>>` (prefetched yt-dlp pipe) into `AsyncRead`.
struct ChannelReader {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl ChannelReader {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            buf: Vec::new(),
            pos: 0,
        }
    }
}

impl AsyncRead for ChannelReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        loop {
            if self.pos < self.buf.len() {
                let remaining = &self.buf[self.pos..];
                let to_copy = remaining.len().min(out.remaining());
                out.put_slice(&remaining[..to_copy]);
                self.pos += to_copy;
                if self.pos >= self.buf.len() {
                    self.buf.clear();
                    self.pos = 0;
                }
                return Poll::Ready(Ok(()));
            }
            match self.rx.poll_recv(cx) {
                Poll::Ready(Some(chunk)) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    self.buf = chunk;
                    self.pos = 0;
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
pub(super) async fn stream_opus_audio(state: &AppState, audio: &ResolvedAudio) -> AppResult<()> {
    let use_ytdlp_pipe = audio.is_music
        && (audio.input_source.starts_with("http://")
            || audio.input_source.starts_with("https://"));

    let prefetched_pipe = if use_ytdlp_pipe {
        state.prefetch.take_music_pipe(&audio.item.id)
    } else {
        None
    };

    let (mut ytdlp_child, prefetched_rx) = if let Some(pipe) = prefetched_pipe {
        tracing::info!(item_id = %audio.item.id, "using pre-buffered music pipe for instant start");
        (Some(pipe.child), Some(pipe.rx))
    } else if use_ytdlp_pipe {
        let child = Command::new("yt-dlp")
            .args([
                "--no-playlist",
                "--no-warnings",
                "--quiet",
                "-f",
                "bestaudio/best",
                "-o",
                "-",
                &audio.input_source,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::NotFound {
                    AppError::service_unavailable("yt-dlp não encontrado no servidor")
                } else {
                    AppError::service_unavailable(format!("Falha ao iniciar yt-dlp: {err}"))
                }
            })?;
        (Some(child), None)
    } else {
        (None, None)
    };

    if matches!(
        state.capabilities.status("media.encoding.libopus"),
        Some(crate::infrastructure::hardware::capabilities::CapabilityStatus::Unavailable)
    ) {
        if let Some(ref mut yt) = ytdlp_child {
            let _ = yt.kill().await;
            let _ = yt.wait().await;
        }
        return Err(AppError::service_unavailable(
            "Encoder Opus indisponível no snapshot de capacidades; atualize as capacidades após corrigir o FFmpeg",
        ));
    }

    let threads = u16::try_from(
        state
            .capabilities
            .get::<usize>("cpu.available_threads")?
            .unwrap_or(2)
            .clamp(1, 64),
    )
    .unwrap_or(2);

    let ffmpeg = crate::infrastructure::streamforge_media::audio_live()?;
    let cancel = CancellationToken::new();
    let (pkt_tx, mut pkt_rx) = mpsc::channel::<Packet>(16);

    #[allow(clippy::cast_possible_truncation)]
    let opus_config = OpusStreamConfig {
        channels: 2,
        bit_rate: if audio.is_music { 64_000 } else { 96_000 },
        frame_duration: FrameDuration::Ms20,
        threads,
        seek: None,
        volume: (audio.volume_gain as f32).clamp(0.0, 16.0),
        realtime: false,
    };

    let playback_for_gain = state.playback.clone();
    let target_for_gain = audio.target_adapter;
    let live_gain: streamforge_rs::ffmpeg::opus_stream::GainFn = Arc::new(move || {
        f32::from(playback_for_gain.music_volume_for(target_for_gain).min(100)) / 100.0
    });

    let cancel_for_enc = cancel.clone();
    let is_music = audio.is_music;
    let input_path = PathBuf::from(&audio.input_source);
    let ytdlp_stdout = ytdlp_child.as_mut().and_then(|yt| yt.stdout.take());

    let encoder_task = tokio::spawn(async move {
        if let Some(rx) = prefetched_rx {
            let mut reader = ChannelReader::new(rx);
            if is_music {
                Box::pin(ffmpeg.opus_stream_reader_live_gain(
                    &mut reader,
                    opus_config,
                    live_gain,
                    &pkt_tx,
                    &cancel_for_enc,
                ))
                .await
            } else {
                ffmpeg
                    .opus_stream_reader(&mut reader, opus_config, &pkt_tx, &cancel_for_enc)
                    .await
            }
        } else if let Some(mut stdout) = ytdlp_stdout {
            if is_music {
                Box::pin(ffmpeg.opus_stream_reader_live_gain(
                    &mut stdout,
                    opus_config,
                    live_gain,
                    &pkt_tx,
                    &cancel_for_enc,
                ))
                .await
            } else {
                ffmpeg
                    .opus_stream_reader(&mut stdout, opus_config, &pkt_tx, &cancel_for_enc)
                    .await
            }
        } else if is_music {
            Box::pin(ffmpeg.opus_stream_live_gain(
                &input_path,
                opus_config,
                live_gain,
                &pkt_tx,
                &cancel_for_enc,
            ))
            .await
        } else {
            ffmpeg
                .opus_stream(&input_path, opus_config, &pkt_tx, &cancel_for_enc)
                .await
        }
    });

    let is_dev = state.env.node_env == crate::config::env::NodeEnv::Development;
    if is_dev {
        tracing::info!(
            item_id = %audio.item.id,
            title = ?audio.item.title,
            is_music = audio.is_music,
            use_ytdlp_pipe,
            music_volume = state.playback.status().music_volume,
            "[DEV][AUDIO] iniciando pipeline Opus Streamforge para distribuidor de mídia"
        );
    }

    let mut clock = AudioFrameClock::new();
    let mut elapsed_ms = 0u64;
    let mut frames_sent = 0u64;
    let mut last_broadcast = Instant::now();

    let wait_for_stop = || {
        let stop_flag = Arc::clone(&state.playback.stop_flag);
        let stop_notify = Arc::clone(&state.playback.stop_notify);
        async move {
            loop {
                if stop_flag.load(Ordering::SeqCst) {
                    return;
                }
                let notified = stop_notify.notified();
                if stop_flag.load(Ordering::SeqCst) {
                    return;
                }
                tokio::select! {
                    biased;
                    () = notified => {}
                    () = tokio::time::sleep(Duration::from_millis(20)) => {}
                }
            }
        }
    };

    loop {
        if state.playback.stop_flag.load(Ordering::SeqCst) {
            cancel.cancel();
            break;
        }

        if state.playback.status().paused {
            tokio::select! {
                biased;
                () = wait_for_stop() => {
                    cancel.cancel();
                    break;
                }
                () = tokio::time::sleep(Duration::from_millis(20)) => {}
            }
            clock.reset();
            continue;
        }

        let packet = tokio::select! {
            biased;
            () = wait_for_stop() => {
                cancel.cancel();
                break;
            }
            pkt = pkt_rx.recv() => match pkt {
                Some(packet) => packet,
                None => break,
            },
        };

        tokio::select! {
            biased;
            () = wait_for_stop() => {
                cancel.cancel();
                break;
            }
            () = clock.wait() => {}
        }

        if state.playback.stop_flag.load(Ordering::SeqCst) {
            cancel.cancel();
            break;
        }

        // Route Opus frames to the target output adapter (`teamspeak`, `discord`, or `browser`).
        let adapter_name = audio.target_adapter.audio_adapter_name();
        let _ = state.media_audio.dispatch_to(
            crate::domain::media::AudioTargets::Only(&[adapter_name]),
            &Arc::from(packet.data),
        );

        frames_sent = frames_sent.saturating_add(1);
        elapsed_ms = elapsed_ms.saturating_add(20);
        {
            let mut guard = state
                .playback
                .inner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.progress_ms = elapsed_ms;
        }

        if last_broadcast.elapsed() >= Duration::from_millis(250) {
            state
                .now_playing
                .update_audio_position(elapsed_ms, Some(audio.duration_ms));
            state.broadcast(
                "playback.progress",
                json!({
                    "progressMs": elapsed_ms,
                    "durationMs": audio.duration_ms,
                }),
            );
            last_broadcast = Instant::now();
        }
    }

    drop(pkt_rx);
    let stopped = state.playback.stop_flag.load(Ordering::SeqCst);
    if stopped {
        cancel.cancel();
        if let Some(ref mut yt) = ytdlp_child {
            let _ = yt.kill().await;
            let _ = yt.wait().await;
        }
    }

    let enc_outcome = encoder_task.await;

    let mut ytdlp_failure: Option<String> = None;
    if let Some(ref mut yt) = ytdlp_child {
        if stopped {
            let _ = yt.kill().await;
            let _ = yt.wait().await;
        } else {
            match tokio::time::timeout(Duration::from_secs(5), yt.wait()).await {
                Ok(Ok(status)) if !status.success() => {
                    ytdlp_failure = Some(format!("yt-dlp encerrou com status {status}"));
                }
                Ok(Ok(_)) => {}
                Ok(Err(err)) => {
                    ytdlp_failure = Some(format!("Falha ao aguardar yt-dlp: {err}"));
                }
                Err(_) => {
                    let _ = yt.kill().await;
                    let _ = yt.wait().await;
                    ytdlp_failure = Some("Timeout aguardando encerramento do yt-dlp".to_owned());
                }
            }
        }
    }

    let stopped = stopped || state.playback.stop_flag.load(Ordering::SeqCst);

    match enc_outcome {
        Ok(Ok(_stats)) => {
            if stopped {
                return Ok(());
            }
            if let Some(reason) = ytdlp_failure {
                return Err(AppError::service_unavailable(reason));
            }
            if frames_sent == 0 {
                return Err(AppError::service_unavailable(
                    "Falha ao decodificar áudio com ffmpeg",
                ));
            }
            Ok(())
        }
        Ok(Err(err)) => {
            if stopped {
                Ok(())
            } else {
                if is_dev {
                    tracing::warn!(
                        item_id = %audio.item.id,
                        frames_sent,
                        error = %err,
                        "[DEV][AUDIO] falha no pipeline Opus Streamforge"
                    );
                }
                Err(AppError::service_unavailable(format!(
                    "Falha no streaming de áudio ({err})"
                )))
            }
        }
        Err(join_err) => {
            if stopped {
                Ok(())
            } else {
                Err(AppError::service_unavailable(format!(
                    "Tarefa de encoding Opus interrompida: {join_err}"
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn blocked_audio_stream_cancels_immediately_on_stop() {
        use std::collections::HashMap;
        use std::time::Duration;

        use super::*;
        use crate::config::env::Environment;
        use crate::domain::audio::playback::PlaybackItem;
        use crate::domain::prefetch::PrefetchedPipe;
        use crate::infrastructure::db::Database;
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

        // Simulate a stalled yt-dlp/network pipe: keep `_tx` alive without sending bytes
        // and attach a sleeping child process so FFmpeg stays blocked waiting for input.
        let (_tx, rx) = mpsc::channel::<Vec<u8>>(4);
        let stalled_child = Command::new("sleep")
            .arg("30")
            .kill_on_drop(true)
            .spawn()
            .expect("spawn sleep");
        state.prefetch.insert_music_pipe_for_test(
            "stalled-cancel-test",
            PrefetchedPipe {
                rx,
                child: stalled_child,
            },
        );

        let audio = ResolvedAudio {
            item: PlaybackItem {
                id: "stalled-cancel-test".to_owned(),
                sound_id: 0,
                music_id: Some(1),
                command_id: None,
                requested_by: "tester".to_owned(),
                requested_name: Some("Tester".to_owned()),
                source: "test".to_owned(),
                target_adapter: crate::domain::history::MediaTarget::TeamSpeak,
                title: Some("Stalled Stream".to_owned()),
            },
            input_source: "https://example.com/stalled-audio".to_owned(),
            duration_ms: 60_000,
            volume_gain: 1.0,
            is_music: true,
            target_adapter: crate::domain::history::MediaTarget::TeamSpeak,
        };

        let stop_state = state.clone();
        let stopper = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            stop_state.playback.stop();
        });

        let started = Instant::now();
        let res = tokio::time::timeout(Duration::from_secs(3), stream_opus_audio(&state, &audio))
            .await
            .expect(
                "blocked audio stream must cancel immediately rather than wait for 60s FFmpeg timeout",
            );
        let _ = stopper.await;

        assert!(
            res.is_ok(),
            "cancelled stream should return Ok(()), got {res:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancellation took too long: {:?}",
            started.elapsed()
        );
    }
}
