//! Typed Docker CLI operations executed only when running inside a Linux Docker container.
//! Never allows arbitrary arguments or shell execution.

use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use super::contracts::{
    ContainerAction, ContainerEntry, ContainerLogsResponse, HostContainersResponse, MAX_LOG_BYTES,
    is_protected_container, is_valid_container_name, sanitize_log_output,
};

const DOCKER_DEFAULT_TIMEOUT: Duration = Duration::from_secs(12);
const DOCKER_CONTROL_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone)]
pub enum DockerError {
    Timeout,
    NotFound,
    PermissionDenied,
    BinaryMissing,
    ContainerNotAllowed(String),
    ProtectedContainer(String),
    InvalidInput(String),
    CommandFailed(String),
}

impl DockerError {
    #[must_use]
    pub fn user_message(&self) -> String {
        match self {
            Self::Timeout => "A operação excedeu o tempo limite.".to_owned(),
            Self::NotFound => "Container não encontrado.".to_owned(),
            Self::PermissionDenied => "Sem permissão para acessar o Docker.".to_owned(),
            Self::BinaryMissing => "Docker não encontrado neste container.".to_owned(),
            Self::ContainerNotAllowed(name) => {
                format!("Container '{name}' não está na lista de containers permitidos.")
            }
            Self::ProtectedContainer(name) => format!(
                "Operação bloqueada: '{name}' é um container protegido do controlador e não pode ser interrompido remotamente."
            ),
            Self::InvalidInput(msg) => msg.clone(),
            Self::CommandFailed(_) => {
                "Falha ao executar a operação Docker. Verifique os logs do servidor.".to_owned()
            }
        }
    }
}

async fn run_docker(args: &[&str], timeout: Duration) -> Result<(String, String), DockerError> {
    let mut cmd = Command::new("docker");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => DockerError::BinaryMissing,
        std::io::ErrorKind::PermissionDenied => DockerError::PermissionDenied,
        _ => DockerError::CommandFailed(err.to_string()),
    })?;

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| DockerError::Timeout)?
        .map_err(|err| DockerError::CommandFailed(err.to_string()))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();

    if !output.status.success() {
        if stderr.to_ascii_lowercase().contains("permission denied") {
            return Err(DockerError::PermissionDenied);
        }
        if stderr.contains("No such object:") || stderr.contains("No such container:") {
            return Err(DockerError::NotFound);
        }
        return Err(DockerError::CommandFailed(if stderr.is_empty() {
            stdout
        } else {
            stderr
        }));
    }
    Ok((stdout, stderr))
}

pub async fn list_containers<S: std::hash::BuildHasher>(
    allowed: &HashSet<String, S>,
) -> HostContainersResponse {
    match run_docker(
        &["ps", "-a", "--format", "{{json .}}"],
        DOCKER_DEFAULT_TIMEOUT,
    )
    .await
    {
        Ok((stdout, _)) => {
            let mut entries = Vec::new();
            for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
                let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                    continue;
                };
                let Some(name) = val.get("Names").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let Some(state) = val.get("State").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let Some(status) = val.get("Status").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                entries.push(ContainerEntry {
                    name: name.to_owned(),
                    state: state.to_owned(),
                    status: status.to_owned(),
                    allowed: allowed.contains(name),
                    protected: is_protected_container(name),
                });
            }
            let running = entries.iter().filter(|e| e.state == "running").count();
            let total = entries.len();
            let inactive = total.saturating_sub(running);
            HostContainersResponse {
                available: true,
                running,
                total,
                summary: format!("{running} ativos • {inactive} não ativos • {total} total"),
                entries,
            }
        }
        Err(_) => HostContainersResponse {
            available: false,
            running: 0,
            total: 0,
            summary: "Indisponível".to_owned(),
            entries: Vec::new(),
        },
    }
}

pub async fn container_exists(name: &str) -> Result<bool, DockerError> {
    if !is_valid_container_name(name) {
        return Err(DockerError::InvalidInput(
            "Nome de container inválido.".to_owned(),
        ));
    }
    match run_docker(
        &["container", "inspect", "--format", "{{.Name}}", name],
        DOCKER_DEFAULT_TIMEOUT,
    )
    .await
    {
        Ok((stdout, _)) => Ok(stdout.trim_start_matches('/') == name),
        Err(DockerError::NotFound) => Ok(false),
        Err(err) => Err(err),
    }
}

pub async fn container_logs<S: std::hash::BuildHasher>(
    name: &str,
    tail: u16,
    allowed: &HashSet<String, S>,
    secrets: &[&str],
) -> Result<ContainerLogsResponse, DockerError> {
    if !is_valid_container_name(name) {
        return Err(DockerError::InvalidInput(
            "Nome de container inválido.".to_owned(),
        ));
    }
    if !allowed.contains(name) {
        return Err(DockerError::ContainerNotAllowed(name.to_owned()));
    }
    if !container_exists(name).await? {
        return Err(DockerError::NotFound);
    }
    let tail_str = tail.to_string();
    let (stdout, stderr) = run_docker(
        &["logs", "--tail", &tail_str, "--timestamps", name],
        DOCKER_DEFAULT_TIMEOUT,
    )
    .await?;
    let combined = match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}\n{stderr}"),
        (false, true) => stdout,
        (true, false) => stderr,
        (true, true) => String::new(),
    };
    let truncated = combined.len() > MAX_LOG_BYTES;
    let sanitized = if combined.is_empty() {
        "Sem logs.".to_owned()
    } else {
        sanitize_log_output(&combined, secrets, MAX_LOG_BYTES)
    };
    Ok(ContainerLogsResponse {
        container: name.to_owned(),
        tail,
        logs: sanitized,
        truncated,
    })
}

pub async fn control_container<S: std::hash::BuildHasher>(
    name: &str,
    action: ContainerAction,
    allowed: &HashSet<String, S>,
) -> Result<(), DockerError> {
    if !is_valid_container_name(name) {
        return Err(DockerError::InvalidInput(
            "Nome de container inválido.".to_owned(),
        ));
    }
    if !allowed.contains(name) {
        return Err(DockerError::ContainerNotAllowed(name.to_owned()));
    }
    if matches!(action, ContainerAction::Stop | ContainerAction::Restart)
        && is_protected_container(name)
    {
        return Err(DockerError::ProtectedContainer(name.to_owned()));
    }
    if !container_exists(name).await? {
        return Err(DockerError::NotFound);
    }
    let _ = run_docker(&[action.as_str(), name], DOCKER_CONTROL_TIMEOUT).await?;
    Ok(())
}
