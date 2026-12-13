use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::domain::voice::bootstrap::{resolve_piper_bin, validate_native_binary};
use crate::domain::voice::engine::{
    AudioFormat, BoundedTtsCache, CachedTtsEntry, ProviderCapabilities, ProviderCategory,
    ProviderHealth, ProviderLifecycleState, SynthesisRequest, SynthesisResult, TtsCacheKey,
    TtsProvider, VoiceError,
};
use crate::domain::voice::ports::{
    LocalTtsSynthesizer, TtsSynthesisRequest, TtsSynthesisResult, VoiceProvider,
};
use crate::shared::error::{AppError, AppResult};

/// Offline, local-only Text-to-Speech service compatible with Raspberry Pi 5 and Linux ARM64.
/// Supports `piper` (neural offline ONNX TTS) and `espeak-ng` (lightweight formant TTS)
/// with a bounded SHA-256 synthesis cache for instant wake-word prompts and confirmations.
/// Never contacts external APIs or cloud services.
#[derive(Debug, Clone)]
pub struct LocalTtsService {
    output_dir: PathBuf,
    explicit_piper_bin: Option<String>,
    piper_models_dir: PathBuf,
    espeak_bin: String,
    cache: Arc<Mutex<BoundedTtsCache>>,
}

impl LocalTtsService {
    #[must_use]
    pub fn from_env(data_root: &Path) -> Self {
        let output_dir = data_root.join("tts-cache");
        let explicit_piper_bin = std::env::var("PIPER_BIN")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let piper_models_dir = std::env::var("PIPER_MODELS_DIR")
            .map_or_else(|_| data_root.join("models").join("piper"), PathBuf::from);
        let espeak_bin = std::env::var("ESPEAK_BIN").unwrap_or_else(|_| "espeak-ng".to_owned());
        Self {
            output_dir,
            explicit_piper_bin,
            piper_models_dir,
            espeak_bin,
            cache: Arc::new(Mutex::new(BoundedTtsCache::default())),
        }
    }

    #[must_use]
    pub fn piper_bin(&self) -> String {
        resolve_piper_bin(self.explicit_piper_bin.as_deref())
    }

    /// Returns `(cached_entries, total_cached_bytes)` for observability.
    #[must_use]
    pub fn cache_stats(&self) -> (usize, u64) {
        let guard = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.len(), guard.total_bytes())
    }

    /// Pre-generates and caches a deterministic prompt (e.g. `"Como posso ajudar?"`) so
    /// wake-word acknowledgments play with zero synthesis latency.
    pub fn pregenerate_prompt(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        LocalTtsSynthesizer::synthesize(self, req)
    }

    fn synthesize_with_cache(
        &self,
        req: &TtsSynthesisRequest,
    ) -> AppResult<(TtsSynthesisResult, bool)> {
        let text = req.text.trim();
        if text.is_empty() {
            return Err(AppError::bad_request("Texto TTS não pode ser vazio"));
        }

        let mut cache_key = TtsCacheKey::from_request(&SynthesisRequest {
            text: text.to_owned(),
            provider_id: req.provider.clone(),
            model_id: req.model.clone(),
            voice: req.voice.clone(),
            language: "pt-BR".to_owned(),
            speaker_id: None,
            speed: req.speed,
            volume: req.volume,
        });

        // Replacing a model or its phoneme configuration must never replay old cached speech.
        if req.provider.eq_ignore_ascii_case("piper") {
            let model = self.resolve_piper_model(&req.model);
            let config = model.with_extension("onnx.json");
            for file in [model, config] {
                if let Ok(metadata) = std::fs::metadata(file) {
                    let _ = write!(
                        cache_key.model_id,
                        ":{}:{:?}",
                        metadata.len(),
                        metadata.modified().ok()
                    );
                }
            }
        }

        {
            let guard = self
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(hit) = guard.get(&cache_key) {
                return Ok((
                    TtsSynthesisResult {
                        wav_path: hit.wav_path.clone(),
                        latency_ms: 0,
                    },
                    true,
                ));
            }
        }

        std::fs::create_dir_all(&self.output_dir)?;
        let out_wav = self.output_dir.join(format!(
            "tts-{}-{}.wav",
            &cache_key.text_sha256[..12],
            Uuid::new_v4()
        ));

        let latency_ms = self.synthesize_uncached(req, &out_wav).inspect_err(|_| {
            if out_wav.exists() && let Err(error) = std::fs::remove_file(&out_wav) {
                tracing::warn!(target: "soundbot::voice::tts", %error, "failed to remove incomplete native synthesis");
            }
        })?;

        let size_bytes = std::fs::metadata(&out_wav).map_or(0, |m| m.len());
        if size_bytes > 0 {
            let mut guard = self
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(
                cache_key,
                CachedTtsEntry {
                    wav_path: out_wav.clone(),
                    format: AudioFormat {
                        sample_rate_hz: 22_050,
                        channels: 1,
                        bits_per_sample: 16,
                    },
                    size_bytes,
                },
            );
        }

        Ok((
            TtsSynthesisResult {
                wav_path: out_wav,
                latency_ms,
            },
            false,
        ))
    }

    fn synthesize_uncached(&self, req: &TtsSynthesisRequest, out_wav: &Path) -> AppResult<i64> {
        match req.provider.trim().to_ascii_lowercase().as_str() {
            "piper" => self.synthesize_piper(req, out_wav),
            "espeak" | "espeak-ng" => self.synthesize_espeak(req, out_wav),
            other => Err(AppError::bad_request(format!(
                "Provider TTS local não suportado: '{other}' (use 'piper' ou 'espeak-ng')"
            ))),
        }
    }

    fn synthesize_piper(&self, req: &TtsSynthesisRequest, out_wav: &Path) -> AppResult<i64> {
        let started = Instant::now();
        let model_file = self.resolve_piper_model(&req.model);
        if !model_file.is_file() {
            return Err(AppError::service_unavailable(format!(
                "Modelo Piper '{}' não encontrado em {}",
                req.model,
                model_file.display()
            )));
        }

        // Piper uses length_scale = 1.0 / speed (higher speed => smaller length_scale).
        let length_scale = (1.0 / req.speed.clamp(0.25, 4.0)).clamp(0.25, 4.0);
        let piper_bin = self.piper_bin();
        validate_native_binary(&piper_bin).map_err(AppError::service_unavailable)?;
        let mut command = Command::new(&piper_bin);
        command.args([
            "--model",
            &model_file.to_string_lossy(),
            "--output_file",
            &out_wav.to_string_lossy(),
            "--length_scale",
            &format!("{length_scale:.2}"),
        ]);
        let out = run_native_tts(command, &req.text, out_wav, Duration::from_secs(30))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Erro ao sintetizar TTS com Piper ({}): {}",
                out.status,
                crate::domain::voice::engine::errors::sanitize(stderr.trim(), &[&req.text])
            )));
        }

        Ok(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }

    fn synthesize_espeak(&self, req: &TtsSynthesisRequest, out_wav: &Path) -> AppResult<i64> {
        let started = Instant::now();
        let voice = if req.voice.trim().is_empty() || req.voice.contains('_') {
            "pt-br"
        } else {
            req.voice.as_str()
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let wpm = (165.0 * req.speed.clamp(0.25, 4.0)).round() as u32;
        validate_native_binary(&self.espeak_bin).map_err(AppError::service_unavailable)?;
        let mut command = Command::new(&self.espeak_bin);
        command.args([
            "-v",
            voice,
            "-s",
            &wpm.to_string(),
            "-w",
            &out_wav.to_string_lossy(),
            "--stdin",
        ]);
        let out = run_native_tts(command, &req.text, out_wav, Duration::from_secs(30))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Erro ao sintetizar TTS com eSpeak NG ({}): {}",
                out.status,
                crate::domain::voice::engine::errors::sanitize(stderr.trim(), &[&req.text])
            )));
        }

        Ok(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX))
    }

    fn resolve_piper_model(&self, model: &str) -> PathBuf {
        let path = PathBuf::from(model);
        if path.is_absolute() {
            return path;
        }
        let filename = if Path::new(model)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
        {
            model.to_owned()
        } else {
            format!("{model}.onnx")
        };
        self.piper_models_dir.join(filename)
    }

    fn probe_binary(bin: &str, flag: &str) -> (bool, Option<i64>) {
        let started = Instant::now();
        let Ok(native_bin) = validate_native_binary(bin) else {
            return (false, None);
        };
        let ok = Command::new(native_bin)
            .arg(flag)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(0);
        (ok, if ok { Some(ms) } else { None })
    }
}

impl LocalTtsSynthesizer for LocalTtsService {
    fn validate_model(&self, provider: &str, model_id: &str) -> AppResult<()> {
        std::fs::create_dir_all(&self.output_dir)?;
        let wav = self
            .output_dir
            .join(format!("validate-{}.wav", Uuid::new_v4()));
        let request = TtsSynthesisRequest {
            text: "Teste de voz.".to_owned(),
            provider: provider.to_owned(),
            model: model_id.to_owned(),
            voice: model_id.to_owned(),
            speed: 1.0,
            volume: 50,
        };
        let result = self.synthesize_uncached(&request, &wav).and_then(|_| {
            let bytes = std::fs::read(&wav)?;
            crate::domain::voice::engine::parse_wav_to_canonical_16k_mono(&bytes).map_err(
                |_| AppError::service_unavailable("Modelo Piper produziu áudio inválido"),
            )?;
            Ok(())
        });
        if wav.exists() {
            std::fs::remove_file(&wav)?;
        }
        result
    }
    fn invalidate_model(&self, _model_id: &str) {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn synthesize(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        self.synthesize_with_cache(req)
            .map(|(res, _)| res)
            .map_err(|err| {
                let mut error =
                    err.into_voice_error(&req.provider, "tts", Some(&req.model), Some(&req.voice));
                error.technical_details = crate::domain::voice::engine::errors::sanitize(
                    &error.technical_details,
                    &[&req.text],
                );
                AppError::from(error)
            })
    }

    fn probe_providers(&self) -> Vec<VoiceProvider> {
        let piper_bin = self.piper_bin();
        let (piper_ok, piper_ms) = Self::probe_binary(&piper_bin, "--help");
        let (espeak_ok, espeak_ms) = Self::probe_binary(&self.espeak_bin, "--version");

        vec![
            VoiceProvider {
                id: "piper".to_owned(),
                name: "Piper TTS (Local Offline)".to_owned(),
                kind: "tts".to_owned(),
                available: piper_ok,
                latency_ms: piper_ms,
                error: if piper_ok {
                    None
                } else {
                    Some(format!(
                        "Binário '{piper_bin}' não encontrado (ARM64/RPi5: execute a instalação nativa de voz)"
                    ))
                },
            },
            VoiceProvider {
                id: "espeak-ng".to_owned(),
                name: "eSpeak NG (Local Offline)".to_owned(),
                kind: "tts".to_owned(),
                available: espeak_ok,
                latency_ms: espeak_ms,
                error: if espeak_ok {
                    None
                } else {
                    Some(format!(
                        "Binário '{}' não encontrado (Debian/RPi5: apt install espeak-ng)",
                        self.espeak_bin
                    ))
                },
            },
        ]
    }
}

impl TtsProvider for LocalTtsService {
    fn id(&self) -> &'static str {
        "piper"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            offline: true,
            streaming: false,
            supports_custom_models: true,
            commercial_opt_in: false,
            languages: vec!["pt-BR".to_owned(), "en".to_owned()],
            sample_rates_hz: vec![22_050],
        }
    }

    fn health(&self) -> ProviderHealth {
        let probes = self.probe_providers();
        let piper = probes.into_iter().find(|p| p.id == "piper");
        let (available, latency_ms, error) = piper.map_or((false, None, None), |p| {
            (p.available, p.latency_ms, p.error)
        });
        ProviderHealth {
            provider_id: "piper".to_owned(),
            display_name: "Piper Neural TTS (Offline)".to_owned(),
            category: ProviderCategory::Tts,
            state: if available {
                ProviderLifecycleState::Operational
            } else {
                ProviderLifecycleState::Unavailable
            },
            capabilities: self.capabilities(),
            latency_ms,
            detail: Some(format!("binary={}", self.piper_bin())),
            last_error: error,
        }
    }

    fn synthesize(&self, req: &SynthesisRequest) -> Result<SynthesisResult, VoiceError> {
        let legacy = TtsSynthesisRequest {
            text: req.text.clone(),
            provider: req.provider_id.clone(),
            model: req.model_id.clone(),
            voice: req.voice.clone(),
            speed: req.speed,
            volume: req.volume,
        };
        let (res, cache_hit) = self.synthesize_with_cache(&legacy).map_err(|err| {
            let mut error = err.into_voice_error(
                &req.provider_id,
                "tts",
                Some(&req.model_id),
                Some(&req.voice),
            );
            error.technical_details = crate::domain::voice::engine::errors::sanitize(
                &error.technical_details,
                &[&req.text],
            );
            error
        })?;
        Ok(SynthesisResult {
            provider_id: req.provider_id.clone(),
            wav_path: res.wav_path,
            format: AudioFormat {
                sample_rate_hz: 22_050,
                channels: 1,
                bits_per_sample: 16,
            },
            latency_ms: res.latency_ms,
            cache_hit,
        })
    }
}

// Provider-specific child execution: bounded input, diagnostics, and wall-clock deadline.
fn run_native_tts(
    mut command: Command,
    text: &str,
    out_wav: &Path,
    timeout: Duration,
) -> AppResult<std::process::Output> {
    if text.len() > 16 * 1024 {
        return Err(AppError::bad_request("Texto TTS excede 16 KiB"));
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            AppError::service_unavailable(format!("Falha ao iniciar sintetizador nativo: {err}"))
        })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AppError::internal("Sintetizador sem stdin"))?;
    let input = format!("{text}\n");
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| AppError::internal("Sintetizador sem stderr"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr
            .take(64 * 1024)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if std::fs::metadata(out_wav).is_ok_and(|metadata| metadata.len() > 10 * 1024 * 1024) {
            let _ = child.kill();
            let _ = child.wait();
            break Err(AppError::bad_request(
                "Áudio TTS excedeu 10 MiB; reduza o texto",
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(AppError::service_unavailable("Timeout na síntese nativa"));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(AppError::service_unavailable(format!(
                    "Falha no sintetizador nativo: {err}"
                )));
            }
        }
    };
    let written = writer.join();
    let stderr = reader
        .join()
        .map_err(|_| AppError::internal("Falha na leitura do sintetizador"))??;
    let status = status?;
    written.map_err(|_| AppError::internal("Falha no envio ao sintetizador"))??;
    Ok(std::process::Output {
        status,
        stdout: Vec::new(),
        stderr,
    })
}
