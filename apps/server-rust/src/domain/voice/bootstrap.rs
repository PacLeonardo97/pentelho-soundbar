//! Native executable discovery and bounded model archive installation.
//! Development startup never installs packages or creates environments.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[must_use]
pub fn resolve_native_bin(explicit: Option<&str>, name: &str) -> String {
    if let Some(bin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return bin.to_owned();
    }
    let installed = Path::new("/opt/voice-native/bin").join(name);
    if installed.is_file() {
        return installed.to_string_lossy().into_owned();
    }
    let local = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/voice-native/install/bin")
        .join(name);
    if local.is_file() {
        return local.to_string_lossy().into_owned();
    }
    name.to_owned()
}

/// Only native executables may be selected for voice inference. Explicit
/// overrides do not permit an interpreter script to reintroduce a hidden runtime.
pub fn validate_native_binary(binary: &str) -> Result<PathBuf, String> {
    use std::io::Read;
    let path = if Path::new(binary).components().count() > 1 {
        PathBuf::from(binary)
    } else {
        std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join(binary))
                    .find(|path| path.is_file())
            })
            .ok_or_else(|| format!("Binário nativo '{binary}' não encontrado"))?
    };
    let mut file = std::fs::File::open(&path)
        .map_err(|error| format!("Binário nativo indisponível: {error}"))?;
    let mut magic = [0_u8; 4];
    file.read_exact(&mut magic)
        .map_err(|error| format!("Binário nativo inválido: {error}"))?;
    if !matches!(
        magic,
        [0x7f, b'E', b'L', b'F']
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xca, 0xfe, 0xba, 0xbe | 0xbf]
            | [0xbe, 0xba, 0xfe, 0xca]
    ) {
        return Err(
            "O runtime de voz deve ser um executável nativo ELF ou Mach-O; scripts não são aceitos"
                .to_owned(),
        );
    }
    Ok(path)
}

#[must_use]
pub fn resolve_piper_bin(explicit: Option<&str>) -> String {
    resolve_native_bin(explicit, "piper_exe")
}

#[must_use]
pub fn is_espeak_available() -> bool {
    let bin = std::env::var("ESPEAK_BIN").unwrap_or_else(|_| "espeak-ng".to_owned());
    Command::new(bin)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Extract exactly one model directory into a private staging directory. Validate
/// every entry before writing and publish by rename; never overwrite a model.
pub fn extract_zip_to_dir(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    if archive.len() > 4096 {
        return Err("Arquivo ZIP contém entradas demais".into());
    }
    let mut total = 0_u64;
    let mut model_root: Option<PathBuf> = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let path = entry
            .enclosed_name()
            .ok_or("Caminho inválido no arquivo ZIP")?;
        let root = path.components().next().ok_or("Entrada ZIP vazia")?;
        let root = PathBuf::from(root.as_os_str());
        if model_root
            .as_ref()
            .is_some_and(|existing| *existing != root)
        {
            return Err("ZIP deve conter um único diretório de modelo".into());
        }
        model_root = Some(root);
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170_000 == 0o120_000)
        {
            return Err("Links simbólicos não são permitidos em modelos".into());
        }
        total = total
            .checked_add(entry.size())
            .ok_or("Tamanho ZIP inválido")?;
        if total > 4 * 1024 * 1024 * 1024 {
            return Err("Modelo descompactado excede 4 GiB".into());
        }
    }
    let model_root = model_root.ok_or("Arquivo ZIP vazio")?;
    std::fs::create_dir_all(dest_dir).map_err(|error| error.to_string())?;
    let target = dest_dir.join(&model_root);
    if target.exists() {
        return Err("Modelo já instalado; remova-o antes de reinstalar".into());
    }
    let staging = dest_dir.join(format!(".extract-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&staging).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    let result = (|| {
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
            let path = staging.join(entry.enclosed_name().ok_or("Caminho ZIP inválido")?);
            if entry.is_dir() {
                std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
            } else {
                std::fs::create_dir_all(path.parent().ok_or("Caminho ZIP inválido")?)
                    .map_err(|error| error.to_string())?;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|error| error.to_string())?;
                std::io::copy(&mut entry, &mut file).map_err(|error| error.to_string())?;
                file.sync_all().map_err(|error| error.to_string())?;
            }
        }
        let extracted = staging.join(model_root);
        if !extracted.is_dir() {
            return Err("ZIP não contém um diretório de modelo".into());
        }
        std::fs::rename(extracted, target).map_err(|error| error.to_string())
    })();
    if let Err(error) = std::fs::remove_dir_all(&staging) {
        tracing::warn!(target: "soundbot::voice::models", error = %error, "model extraction staging cleanup failed");
    }
    result
}
