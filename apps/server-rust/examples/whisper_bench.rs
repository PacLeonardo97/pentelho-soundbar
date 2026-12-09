//! Reproducible offline benchmark for Whisper GGML models (Tiny, Base, Small and `Q5_1`).
//!
//! Run on macOS or Raspberry Pi 5 (Linux ARM64):
//! ```text
//! cargo run --release --example whisper_bench -- \
//!   --models-dir /app/data/models/whisper \
//!   --wav /path/to/sample_16k_mono.wav \
//!   --threads 2,3,4 \
//!   --lang pt
//! ```
//!
//! When `--wav` is omitted, the benchmark synthesizes a 3-second 16 kHz mono test buffer
//! so load time, memory footprint, and baseline inference latency can still be measured.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use soundbot_server::domain::voice::whisper::{WhisperRecognizer, WhisperTranscribeOptions};

fn parse_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn read_wav_16k_mono(path: &Path) -> Result<Vec<i16>, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("expected uncompressed 16-bit PCM WAV file (16 kHz mono)".to_string());
    }
    let mut offset = 12usize;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        offset += 8;
        if id == b"data" {
            let end = offset.saturating_add(size).min(bytes.len());
            let (chunks, _) = bytes[offset..end].as_chunks::<2>();
            let pcm = chunks
                .iter()
                .map(|chunk| i16::from_le_bytes(*chunk))
                .collect();
            return Ok(pcm);
        }
        offset = offset.saturating_add(size);
    }
    Err("WAV data chunk not found".to_string())
}

fn read_rss_mb() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn synthetic_3s_tone() -> Vec<i16> {
    let mut samples = Vec::with_capacity(16_000 * 3);
    for i in 0..(16_000 * 3) {
        let t = i as f32 / 16_000.0;
        let v = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 2000.0;
        samples.push(v as i16);
    }
    samples
}

#[allow(clippy::cast_precision_loss)]
fn main() {
    let args: Vec<String> = env::args().collect();
    let models_dir = parse_arg(&args, "--models-dir")
        .map_or_else(|| PathBuf::from("./data/models/whisper"), PathBuf::from);
    let lang = parse_arg(&args, "--lang").unwrap_or_else(|| "pt-BR".to_string());
    let threads_list: Vec<u8> = parse_arg(&args, "--threads")
        .unwrap_or_else(|| "2,3,4".to_string())
        .split(',')
        .filter_map(|part| part.trim().parse::<u8>().ok())
        .collect();

    let (pcm, audio_label) = if let Some(path) = parse_arg(&args, "--wav") {
        match read_wav_16k_mono(Path::new(&path)) {
            Ok(samples) => (samples, path),
            Err(err) => {
                eprintln!("Error loading WAV: {err}");
                std::process::exit(1);
            }
        }
    } else {
        (synthetic_3s_tone(), "synthetic-3s-16khz-tone".to_string())
    };

    let audio_secs = pcm.len() as f64 / 16_000.0;
    let candidates = [
        "ggml-tiny.bin",
        "ggml-tiny-q5_1.bin",
        "ggml-base.bin",
        "ggml-base-q5_1.bin",
        "ggml-small.bin",
        "ggml-small-q5_1.bin",
    ];

    println!("=== Whisper Offline Benchmark ===");
    println!("Models dir : {}", models_dir.display());
    println!("Audio      : {audio_label} ({audio_secs:.2}s)");
    println!("Language   : {lang}");
    println!("Threads    : {threads_list:?}");
    println!();
    println!(
        "{:<22} {:>8} {:>10} {:>10} {:>8} {:>10}  Transcript",
        "Model", "Threads", "Load(ms)", "Infer(ms)", "RTF", "RSS(MB)"
    );

    let mut found_any = false;
    for file in candidates {
        let model_path = models_dir.join(file);
        if !model_path.is_file() {
            continue;
        }
        found_any = true;
        for &threads in &threads_list {
            let recognizer = WhisperRecognizer::new(models_dir.clone());
            let opts = WhisperTranscribeOptions {
                model_id: file.to_string(),
                language: lang.clone(),
                threads,
                timeout_ms: 30_000,
                initial_prompt: None,
            };
            let t_load = Instant::now();
            let first = recognizer.transcribe_pcm(&pcm, &opts);
            let cold_ms = t_load.elapsed().as_millis();
            match first {
                Ok(_cold_result) => {
                    let t_warm = Instant::now();
                    match recognizer.transcribe_pcm(&pcm, &opts) {
                        Ok(warm) => {
                            let warm_ms = t_warm.elapsed().as_millis();
                            let load_est_ms = cold_ms.saturating_sub(warm_ms);
                            let rtf = (warm_ms as f64 / 1000.0) / audio_secs.max(0.001);
                            let rss = read_rss_mb()
                                .map_or_else(|| "n/a".to_string(), |m| format!("{m:.1}"));
                            println!(
                                "{file:<22} {threads:>8} {load_est_ms:>10} {warm_ms:>10} {rtf:>8.2} {rss:>10}  {:?}",
                                warm.text
                            );
                        }
                        Err(err) => {
                            eprintln!("{file} (threads={threads}) warm inference failed: {err}");
                        }
                    }
                }
                Err(err) => {
                    eprintln!("{file} (threads={threads}) load/inference failed: {err}");
                }
            }
            recognizer.unload();
        }
    }

    if !found_any {
        println!(
            "No GGML models found in {}. Download models via /voice-models or place ggml-*.bin files there.",
            models_dir.display()
        );
    }
}
