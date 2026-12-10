use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::env::NodeEnv;

/// Summary returned by the development `.venv` voice dependency bootstrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevVoiceBootstrapReport {
    pub venv_dir: PathBuf,
    pub created_venv: bool,
    pub installed_packages: Vec<String>,
    pub espeak_available: bool,
}

/// Resolves the local `.venv` directory (`VOICE_VENV_DIR` or `<base_dir>/.venv`).
#[must_use]
pub fn resolve_venv_dir(base_dir: &Path) -> PathBuf {
    std::env::var("VOICE_VENV_DIR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map_or_else(|| base_dir.join(".venv"), PathBuf::from)
}

#[must_use]
pub fn venv_python_path(venv_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        venv_dir.join("Scripts").join("python.exe")
    }
    #[cfg(not(windows))]
    {
        venv_dir.join("bin").join("python3")
    }
}

#[must_use]
pub fn venv_pip_path(venv_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        venv_dir.join("Scripts").join("pip.exe")
    }
    #[cfg(not(windows))]
    {
        venv_dir.join("bin").join("pip")
    }
}

#[must_use]
pub fn venv_piper_path(venv_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        venv_dir.join("Scripts").join("piper.exe")
    }
    #[cfg(not(windows))]
    {
        venv_dir.join("bin").join("piper")
    }
}

/// Resolves the Python executable for Vosk: explicit override -> local `.venv` -> `python3`.
#[must_use]
pub fn resolve_vosk_python_bin(explicit: Option<&str>, venv_dir: &Path) -> String {
    if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return bin.to_owned();
    }
    let venv_py = venv_python_path(venv_dir);
    if venv_py.is_file() {
        return venv_py.to_string_lossy().into_owned();
    }
    "python3".to_owned()
}

/// Resolves the Piper binary for local TTS:
/// 1. Explicit `PIPER_BIN` override
/// 2. Standalone native C++ Piper binaries (zero Python dependency: `/opt/piper/piper`, `/usr/local/bin/piper`, `/opt/homebrew/bin/piper`)
/// 3. Legacy `.venv/bin/piper` fallback
/// 4. `"piper"` on `PATH`
#[must_use]
pub fn resolve_piper_bin(explicit: Option<&str>, venv_dir: &Path) -> String {
    if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return bin.to_owned();
    }
    for native_candidate in [
        "/opt/piper/piper",
        "/usr/local/bin/piper",
        "/opt/homebrew/bin/piper",
    ] {
        if Path::new(native_candidate).is_file() {
            return native_candidate.to_owned();
        }
    }
    let venv_piper = venv_piper_path(venv_dir);
    if venv_piper.is_file() {
        return venv_piper.to_string_lossy().into_owned();
    }
    "piper".to_owned()
}

/// Spawns optional legacy `.venv` setup on startup ONLY when explicitly requested via
/// `VOICE_LEGACY_PYTHON_BOOTSTRAP=1` in development mode (`NODE_ENV=development`).
/// The modern native voice stack (Earshot/Energy VAD + Native KWS + Whisper + native C++ Piper)
/// has ZERO Python runtime dependencies (`python3` is kept exclusively for `yt-dlp`).
pub fn spawn_dev_voice_bootstrap(node_env: &NodeEnv, base_dir: &Path) {
    if *node_env != NodeEnv::Development {
        return;
    }
    let legacy_opt_in = std::env::var("VOICE_LEGACY_PYTHON_BOOTSTRAP")
        .is_ok_and(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"));
    if !legacy_opt_in {
        return;
    }

    let venv_dir = resolve_venv_dir(base_dir);
    tokio::task::spawn_blocking(move || match ensure_dev_voice_venv(&venv_dir) {
        Ok(report) => {
            tracing::info!(
                venv = %report.venv_dir.display(),
                created_venv = report.created_venv,
                installed = ?report.installed_packages,
                espeak_available = report.espeak_available,
                "development voice .venv ready"
            );
            if !report.espeak_available {
                tracing::info!(
                    "espeak-ng not found on PATH (optional system binary; install via 'brew install espeak-ng' on macOS or 'apt install espeak-ng' on Linux)"
                );
            }
        }
        Err(err) => {
            tracing::warn!(
                venv = %venv_dir.display(),
                error = %err,
                "development voice .venv auto-bootstrap failed"
            );
        }
    });
}

/// Idempotently creates `<venv_dir>` and installs missing Python voice packages (`vosk`, `piper-tts`).
pub fn ensure_dev_voice_venv(venv_dir: &Path) -> Result<DevVoiceBootstrapReport, String> {
    let py = venv_python_path(venv_dir);
    let mut created_venv = false;

    if !py.is_file() {
        tracing::info!(venv = %venv_dir.display(), "creating development Python .venv for voice providers");
        let status = Command::new("python3")
            .args(["-m", "venv"])
            .arg(venv_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| format!("failed to run 'python3 -m venv': {err}"))?;
        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr);
            return Err(format!("python3 -m venv failed: {}", stderr.trim()));
        }
        created_venv = true;
    }

    let mut missing = Vec::new();
    let has_vosk = Command::new(&py)
        .args(["-c", "import vosk"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !has_vosk {
        missing.push("vosk".to_owned());
    }

    if !venv_piper_path(venv_dir).is_file() {
        missing.push("piper-tts".to_owned());
    }

    if !missing.is_empty() {
        let pip = venv_pip_path(venv_dir);
        tracing::info!(
            venv = %venv_dir.display(),
            packages = ?missing,
            "installing missing offline voice packages into .venv"
        );
        let output = Command::new(&pip)
            .args(["install", "--disable-pip-version-check", "--quiet"])
            .args(&missing)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|err| format!("failed to run '{}': {err}", pip.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "pip install {:?} failed: {}",
                missing,
                stderr.trim()
            ));
        }
    }

    let espeak_available = is_espeak_available();

    Ok(DevVoiceBootstrapReport {
        venv_dir: venv_dir.to_path_buf(),
        created_venv,
        installed_packages: missing,
        espeak_available,
    })
}

/// Returns whether the local offline `espeak-ng` binary is available on PATH.
#[must_use]
pub fn is_espeak_available() -> bool {
    let espeak_bin = std::env::var("ESPEAK_BIN").unwrap_or_else(|_| "espeak-ng".to_owned());
    Command::new(&espeak_bin)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Extracts a downloaded Vosk ZIP archive into `dest_dir` using Python's stdlib `zipfile`.
pub fn extract_zip_to_dir(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let extract = Command::new("python3")
        .args([
            "-m",
            "zipfile",
            "-e",
            &zip_path.to_string_lossy(),
            &dest_dir.to_string_lossy(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("Falha ao extrair modelo Vosk: {err}"))?;

    if !extract.status.success() {
        let stderr = String::from_utf8_lossy(&extract.stderr);
        return Err(format!(
            "Erro ao extrair arquivo ZIP do modelo Vosk: {}",
            stderr.trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_explicit_then_venv_then_system_binaries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let venv = dir.path().join(".venv");

        // Fallback to system PATH when .venv does not exist yet.
        assert_eq!(resolve_vosk_python_bin(None, &venv), "python3");
        assert_eq!(resolve_piper_bin(None, &venv), "piper");

        // Explicit env override always wins.
        assert_eq!(
            resolve_vosk_python_bin(Some("/opt/voice-venv/bin/python3"), &venv),
            "/opt/voice-venv/bin/python3"
        );
        assert_eq!(
            resolve_piper_bin(Some("/opt/voice-venv/bin/piper"), &venv),
            "/opt/voice-venv/bin/piper"
        );

        // Once .venv binaries exist on disk, they are automatically selected.
        let py = venv_python_path(&venv);
        let piper = venv_piper_path(&venv);
        std::fs::create_dir_all(py.parent().expect("bin dir")).expect("mkdir");
        std::fs::write(&py, b"").expect("touch python");
        std::fs::write(&piper, b"").expect("touch piper");

        assert_eq!(
            resolve_vosk_python_bin(None, &venv),
            py.to_string_lossy().as_ref()
        );
        assert_eq!(
            resolve_piper_bin(None, &venv),
            piper.to_string_lossy().as_ref()
        );
    }
}
