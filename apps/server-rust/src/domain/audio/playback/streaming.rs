//! Opus transmission, pacing and playback progress.
use super::{
    AppError, AppResult, AppState, Arc, AudioFrameClock, Command, Duration, Instant, OggOpusReader,
    Ordering, ResolvedAudio, Stdio, build_ffmpeg_opus_args, json,
};

#[allow(clippy::too_many_lines)]
pub(super) async fn stream_opus_to_teamspeak(
    state: &AppState,
    audio: &ResolvedAudio,
) -> AppResult<()> {
    if !state.teamspeak.status().connected {
        return Err(AppError::conflict(
            "Bot desconectado do TeamSpeak para reproduzir áudio",
        ));
    }

    let vol_gain = audio.volume_gain;
    let use_ytdlp_pipe = audio.is_music
        && (audio.input_source.starts_with("http://")
            || audio.input_source.starts_with("https://"));

    let prefetched_pipe = if use_ytdlp_pipe {
        state.prefetch.take_music_pipe(&audio.item.id)
    } else {
        None
    };

    let (mut ytdlp_child, mut prefetched_rx) = if let Some(pipe) = prefetched_pipe {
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

    let ffmpeg_input = if use_ytdlp_pipe {
        "pipe:0".to_owned()
    } else {
        audio.input_source.clone()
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
    let threads = state
        .capabilities
        .get::<usize>("cpu.available_threads")?
        .unwrap_or(2);

    let (mut child, mut decoder_child, pcm_credits) = if audio.is_music {
        // Real-time low-latency volume pipeline for music:
        // yt-dlp/file -> ffmpeg (PCM s16le 48kHz stereo) -> backpressured 20ms Rust PCM gain
        // -> ffmpeg (libopus Ogg with 20ms page_duration + flush_packets) -> TeamSpeak.
        // Backpressure via `Semaphore(10)` caps pre-scaled audio to ~200ms total, giving
        // libopus/Ogg enough frames to emit headers immediately while keeping slider
        // changes in TeamSpeak near-instant (~100-200ms).
        let credits = Arc::new(tokio::sync::Semaphore::new(10));
        let mut dec_cmd = Command::new("ffmpeg");
        dec_cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                &threads.to_string(),
                "-i",
                &ffmpeg_input,
                "-vn",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdin(if use_ytdlp_pipe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut dec = dec_cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::service_unavailable("ffmpeg não encontrado no servidor")
            } else {
                AppError::service_unavailable(format!("Falha ao iniciar decoder ffmpeg: {err}"))
            }
        })?;

        if let Some(mut rx) = prefetched_rx.take()
            && let Some(mut dec_in) = dec.stdin.take()
        {
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                while let Some(chunk) = rx.recv().await {
                    if dec_in.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            });
        } else if let Some(ref mut yt) = ytdlp_child
            && let (Some(mut yt_out), Some(mut dec_in)) = (yt.stdout.take(), dec.stdin.take())
        {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut yt_out, &mut dec_in).await;
            });
        }

        let mut enc_cmd = Command::new("ffmpeg");
        enc_cmd
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                &threads.to_string(),
                "-probesize",
                "32",
                "-analyzeduration",
                "0",
                "-f",
                "s16le",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-i",
                "pipe:0",
                "-c:a",
                "libopus",
                "-b:a",
                "64k",
                "-vbr",
                "on",
                "-application",
                "audio",
                "-frame_duration",
                "20",
                "-flush_packets",
                "1",
                "-page_duration",
                "20000",
                "-f",
                "ogg",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut enc = enc_cmd.spawn().map_err(|err| {
            AppError::service_unavailable(format!("Falha ao iniciar encoder Opus ffmpeg: {err}"))
        })?;

        if let (Some(mut dec_out), Some(mut enc_in)) = (dec.stdout.take(), enc.stdin.take()) {
            let playback_for_gain = state.playback.clone();
            let credits_for_pcm = credits.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                // 20ms at 48kHz stereo s16le = 960 * 2 * 2 = 3840 bytes.
                let mut frame_buf = [0u8; 3840];
                loop {
                    let Ok(permit) = credits_for_pcm.acquire().await else {
                        break;
                    };
                    permit.forget();

                    let mut filled = 0usize;
                    let mut eof = false;
                    while filled < frame_buf.len() {
                        match dec_out.read(&mut frame_buf[filled..]).await {
                            Ok(0) | Err(_) => {
                                eof = true;
                                break;
                            }
                            Ok(n) => filled += n,
                        }
                    }
                    let even_n = filled & !1;
                    if even_n > 0 {
                        let vol = playback_for_gain.status().music_volume;
                        let scaled =
                            crate::domain::audio::pcm::apply_pcm_volume(&frame_buf[..even_n], vol);
                        if enc_in.write_all(&scaled).await.is_err() {
                            break;
                        }
                        let _ = enc_in.flush().await;
                    }
                    if eof {
                        break;
                    }
                }
            });
        }

        (enc, Some(dec), Some(credits))
    } else {
        let args = build_ffmpeg_opus_args(&ffmpeg_input, threads, vol_gain);
        let mut cmd = Command::new("ffmpeg");
        cmd.args(&args)
            .stdin(if use_ytdlp_pipe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut single = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::service_unavailable("ffmpeg não encontrado no servidor")
            } else {
                AppError::service_unavailable(format!("Falha ao iniciar ffmpeg: {err}"))
            }
        })?;

        if let Some(mut rx) = prefetched_rx.take()
            && let Some(mut ff_in) = single.stdin.take()
        {
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                while let Some(chunk) = rx.recv().await {
                    if ff_in.write_all(&chunk).await.is_err() {
                        break;
                    }
                }
            });
        } else if let Some(ref mut yt) = ytdlp_child
            && let (Some(mut yt_out), Some(mut ff_in)) = (yt.stdout.take(), single.stdin.take())
        {
            tokio::spawn(async move {
                let _ = tokio::io::copy(&mut yt_out, &mut ff_in).await;
            });
        }

        (single, None, None)
    };

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::internal("stdout do ffmpeg indisponível"))?;
    let mut stderr_pipe = child.stderr.take();
    let mut reader = if audio.is_music {
        OggOpusReader::with_timeout(stdout, Duration::from_secs(30))
    } else {
        OggOpusReader::new(stdout)
    }
    .map_err(|err| {
        AppError::service_unavailable(format!("Falha ao inicializar leitor Ogg/Opus: {err}"))
    })?;
    let is_dev = state.env.node_env == crate::config::env::NodeEnv::Development;
    if is_dev {
        tracing::info!(
            item_id = %audio.item.id,
            title = ?audio.item.title,
            is_music = audio.is_music,
            use_ytdlp_pipe,
            music_volume = state.playback.status().music_volume,
            "[DEV][AUDIO] iniciando pipeline Opus para TeamSpeak"
        );
    }
    let mut clock = AudioFrameClock::new();
    let mut elapsed_ms = 0u64;
    let mut frames_sent = 0u64;
    let mut last_broadcast = Instant::now();

    loop {
        if state.playback.stop_flag.load(Ordering::SeqCst) {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            break;
        }

        if state.playback.status().paused {
            tokio::time::sleep(Duration::from_millis(20)).await;
            clock.reset();
            continue;
        }

        let Some(frame) = (match reader.next_packet().await {
            Ok(pkt) => pkt,
            Err(io_err) => {
                if let Some(ref credits) = pcm_credits {
                    credits.close();
                }
                let _ = child.kill().await;
                if let Some(ref mut dec) = decoder_child {
                    let _ = dec.kill().await;
                }
                if let Some(ref mut yt) = ytdlp_child {
                    let _ = yt.kill().await;
                }
                let mut err_buf = String::new();
                if let Some(ref mut stderr) = stderr_pipe {
                    use tokio::io::AsyncReadExt;
                    let _ = stderr.read_to_string(&mut err_buf).await;
                }
                let detail = err_buf.trim();
                if is_dev {
                    tracing::warn!(
                        item_id = %audio.item.id,
                        frames_sent,
                        io_error = %io_err,
                        ffmpeg_stderr = detail,
                        "[DEV][AUDIO] falha ao ler pacote Ogg/Opus do pipeline"
                    );
                }
                return Err(AppError::service_unavailable(if detail.is_empty() {
                    format!("Falha no streaming de áudio ({io_err})")
                } else {
                    format!("Falha no streaming de áudio ({io_err}): {detail}")
                }));
            }
        }) else {
            break;
        };

        clock.wait().await;

        if state.playback.stop_flag.load(Ordering::SeqCst) {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            break;
        }

        if let Err(err) = state.teamspeak.send_voice_opus(frame).await {
            if let Some(ref credits) = pcm_credits {
                credits.close();
            }
            let _ = child.kill().await;
            if let Some(ref mut dec) = decoder_child {
                let _ = dec.kill().await;
            }
            if let Some(ref mut yt) = ytdlp_child {
                let _ = yt.kill().await;
            }
            return Err(err);
        }

        if let Some(ref credits) = pcm_credits {
            credits.add_permits(1);
        }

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

    if let Some(ref credits) = pcm_credits {
        credits.close();
    }
    let exit_status = child.wait().await;
    if let Some(ref mut dec) = decoder_child {
        let _ = dec.kill().await;
        let _ = dec.wait().await;
    }
    if let Some(ref mut yt) = ytdlp_child {
        let _ = yt.kill().await;
        let _ = yt.wait().await;
    }
    if frames_sent == 0 && !state.playback.stop_flag.load(Ordering::SeqCst) {
        let mut err_buf = String::new();
        if let Some(ref mut stderr) = stderr_pipe {
            use tokio::io::AsyncReadExt;
            let _ = stderr.read_to_string(&mut err_buf).await;
        }
        let detail = err_buf.trim();
        tracing::warn!(
            ?exit_status,
            stderr = detail,
            is_music = audio.is_music,
            "ffmpeg produced 0 Opus frames"
        );
        return Err(AppError::service_unavailable(if detail.is_empty() {
            "Falha ao decodificar áudio com ffmpeg".to_owned()
        } else {
            format!("Falha no ffmpeg: {detail}")
        }));
    }
    Ok(())
}
