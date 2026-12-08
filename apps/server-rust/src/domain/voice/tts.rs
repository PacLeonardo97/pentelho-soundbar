use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use uuid::Uuid;

use crate::domain::voice::bootstrap::{resolve_piper_bin, resolve_venv_dir};
use crate::domain::voice::ports::{
    LocalTtsSynthesizer, TtsSynthesisRequest, TtsSynthesisResult, VoiceProvider,
};
use crate::shared::error::{AppError, AppResult};

/// Offline, local-only Text-to-Speech service compatible with Raspberry Pi 5 and Linux ARM64.
/// Supports `piper` (neural offline ONNX TTS) and `espeak-ng` (lightweight formant TTS).
/// Never contacts external APIs or cloud services.
#[derive(Debug, Clone)]
pub struct LocalTtsService {
    output_dir: PathBuf,
    explicit_piper_bin: Option<String>,
    venv_dir: PathBuf,
    piper_models_dir: PathBuf,
    espeak_bin: String,
}

impl LocalTtsService {
    #[must_use]
    pub fn from_env(data_root: &Path) -> Self {
        let output_dir = data_root.join("tts-cache");
        let explicit_piper_bin = std::env::var("PIPER_BIN")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let base_dir = std::env::current_dir().unwrap_or_else(|_| data_root.to_path_buf());
        let venv_dir = resolve_venv_dir(&base_dir);
        let piper_models_dir = std::env::var("PIPER_MODELS_DIR")
            .map_or_else(|_| data_root.join("models").join("piper"), PathBuf::from);
        let espeak_bin = std::env::var("ESPEAK_BIN").unwrap_or_else(|_| "espeak-ng".to_owned());
        Self {
            output_dir,
            explicit_piper_bin,
            venv_dir,
            piper_models_dir,
            espeak_bin,
        }
    }

    #[must_use]
    pub fn piper_bin(&self) -> String {
        resolve_piper_bin(self.explicit_piper_bin.as_deref(), &self.venv_dir)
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
        let mut child = Command::new(&piper_bin)
            .args([
                "--model",
                &model_file.to_string_lossy(),
                "--output_file",
                &out_wav.to_string_lossy(),
                "--length_scale",
                &format!("{length_scale:.2}"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                AppError::service_unavailable(format!(
                    "Binário Piper ('{piper_bin}') indisponível: {err}"
                ))
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(req.text.as_bytes()).map_err(|err| {
                AppError::service_unavailable(format!("Falha ao enviar texto ao Piper: {err}"))
            })?;
        }

        let out = child.wait_with_output().map_err(|err| {
            AppError::service_unavailable(format!("Falha ao aguardar Piper: {err}"))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Erro ao sintetizar TTS com Piper: {}",
                stderr.trim()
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
        let out = Command::new(&self.espeak_bin)
            .args([
                "-v",
                voice,
                "-s",
                &wpm.to_string(),
                "-w",
                &out_wav.to_string_lossy(),
                &req.text,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| {
                AppError::service_unavailable(format!(
                    "Binário eSpeak NG ('{}') indisponível: {err}",
                    self.espeak_bin
                ))
            })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(AppError::service_unavailable(format!(
                "Erro ao sintetizar TTS com eSpeak NG: {}",
                stderr.trim()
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
        let ok = Command::new(bin)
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
    fn synthesize(&self, req: &TtsSynthesisRequest) -> AppResult<TtsSynthesisResult> {
        let text = req.text.trim();
        if text.is_empty() {
            return Err(AppError::bad_request("Texto TTS não pode ser vazio"));
        }
        std::fs::create_dir_all(&self.output_dir)?;
        let out_wav = self.output_dir.join(format!("tts-{}.wav", Uuid::new_v4()));

        let latency_ms = match req.provider.trim().to_ascii_lowercase().as_str() {
            "piper" => self.synthesize_piper(req, &out_wav)?,
            "espeak" | "espeak-ng" => self.synthesize_espeak(req, &out_wav)?,
            other => {
                return Err(AppError::bad_request(format!(
                    "Provider TTS local não suportado: '{other}' (use 'piper' ou 'espeak-ng')"
                )));
            }
        };

        Ok(TtsSynthesisResult {
            wav_path: out_wav,
            latency_ms,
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
                        "Binário '{piper_bin}' não encontrado (ARM64/RPi5: instale piper-tts)"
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
