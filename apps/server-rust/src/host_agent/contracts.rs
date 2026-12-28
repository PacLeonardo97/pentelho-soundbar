//! Shared typed contracts, validation rules, and sanitization helpers for
//! host telemetry and Docker container operations.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Maximum container log lines allowed per request.
pub const MAX_LOG_TAIL_LINES: u16 = 200;
/// Default container log lines returned when omitted.
pub const DEFAULT_LOG_TAIL_LINES: u16 = 30;
/// Maximum byte length of sanitized logs returned.
pub const MAX_LOG_BYTES: usize = 32 * 1024;

/// Core `SoundBot` containers that must never be stopped/restarted remotely.
pub const DEFAULT_PROTECTED_CONTAINERS: &[&str] = &[
    "teamspeak-soundbot-server",
    "teamspeak-soundbot-web",
    "pentelho-soundbot-server",
];

/// Validates a Docker container name (`^[a-zA-Z0-9][a-zA-Z0-9_.-]*$`, max 128 chars).
#[must_use]
pub fn is_valid_container_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

/// Validates a shared secret token (32..=512 printable non-space ASCII characters).
#[must_use]
pub fn is_valid_shared_secret(token: &str) -> bool {
    (32..=512).contains(&token.len()) && token.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Strips ANSI escape sequences, C0/C1 control characters (preserving `\n`),
/// neutralizes triple backticks, and redacts any supplied secrets.
#[must_use]
pub fn sanitize_log_output(raw: &str, secrets: &[&str], max_bytes: usize) -> String {
    let mut text = strip_ansi_sequences(raw);
    for secret in secrets {
        if !secret.is_empty() {
            text = text.replace(secret, "[segredo oculto]");
        }
    }
    let cleaned: String = text
        .chars()
        .filter(|&ch| {
            let code = ch as u32;
            code == 10 || (code >= 32 && !(127..=159).contains(&code))
        })
        .collect();
    let neutralized = cleaned.replace("```", "[removed] ");
    if neutralized.len() <= max_bytes {
        return neutralized;
    }
    let mut start = neutralized.len().saturating_sub(max_bytes);
    while start < neutralized.len() && !neutralized.is_char_boundary(start) {
        start += 1;
    }
    neutralized[start..].to_owned()
}

/// Removes ANSI CSI/OSC escape sequences from arbitrary text.
#[must_use]
pub fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\x07' || next == '\\' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Indicates whether a telemetry sample comes from the host namespace or a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricScope {
    Host,
    Container,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
}

impl ContainerAction {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "start" => Some(Self::Start),
            "stop" => Some(Self::Stop),
            "restart" => Some(Self::Restart),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResponse {
    pub scope: MetricScope,
    pub cpu_percent: Option<f64>,
    pub cpu_display: String,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    pub memory_display: String,
    pub temperature_celsius: Option<f64>,
    pub temperature_display: String,
    pub uptime_seconds: u64,
    pub uptime_display: String,
    pub docker_available: bool,
    pub containers_running: usize,
    pub containers_total: usize,
    pub containers_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAddressEntry {
    pub name: String,
    pub family: String,
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostNetworkResponse {
    pub scope: MetricScope,
    pub hostname: String,
    pub addresses: Vec<NetworkAddressEntry>,
    pub gateway: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiskEntry {
    pub filesystem: String,
    pub total_kib: u64,
    pub used_kib: u64,
    pub available_kib: u64,
    pub percent: String,
    pub mount: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostDiskResponse {
    pub scope: MetricScope,
    pub entries: Vec<DiskEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerEntry {
    pub name: String,
    pub state: String,
    pub status: String,
    pub allowed: bool,
    pub protected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostContainersResponse {
    pub available: bool,
    pub running: usize,
    pub total: usize,
    pub summary: String,
    pub entries: Vec<ContainerEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerLogsResponse {
    pub container: String,
    pub tail: u16,
    pub logs: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerControlResponse {
    pub container: String,
    pub action: ContainerAction,
    pub ok: bool,
    pub message: String,
    pub request_id: String,
}

/// Checks whether a container name is a core `SoundBot` container protected from self-shutdown.
#[must_use]
pub fn is_protected_container(name: &str) -> bool {
    DEFAULT_PROTECTED_CONTAINERS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_container_names_strictly() {
        assert!(is_valid_container_name("n8n"));
        assert!(is_valid_container_name("app_1.prod"));
        assert!(!is_valid_container_name(""));
        assert!(!is_valid_container_name("-flag"));
        assert!(!is_valid_container_name("../etc"));
        assert!(!is_valid_container_name("name;rm -rf /"));
        assert!(!is_valid_container_name("name with spaces"));
    }

    #[test]
    fn sanitizes_ansi_fences_and_secrets() {
        let raw =
            "\x1b[31mERROR\x1b[0m ```token=super-secret-value-12345678901234567890```\x07\nline2";
        let sanitized =
            sanitize_log_output(raw, &["super-secret-value-12345678901234567890"], 1024);
        assert!(!sanitized.contains('\x1b'));
        assert!(!sanitized.contains("```"));
        assert!(!sanitized.contains("super-secret-value"));
        assert!(sanitized.contains("[segredo oculto]"));
        assert!(sanitized.contains("line2"));
    }

    #[test]
    fn protects_controller_containers_from_self_shutdown() {
        assert!(is_protected_container("teamspeak-soundbot-server"));
        assert!(is_protected_container("teamspeak-soundbot-web"));
        assert!(!is_protected_container("n8n"));
    }
}
