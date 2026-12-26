//! Configuration for Host Administration, Cloudflare/n8n DNS integrations,
//! and the `TeamSpeak` live Discord panel. Secrets are redacted from `Debug`.

use std::collections::{HashMap, HashSet};

use crate::host_agent::contracts::is_valid_container_name;

/// Returns `true` only when executing inside a Linux Docker container.
/// Always returns `false` on macOS or bare-metal local development runs.
#[must_use]
pub fn detect_container_runtime() -> bool {
    cfg!(target_os = "linux")
        && (std::path::Path::new("/.dockerenv").exists()
            || std::env::var("RUNNING_IN_DOCKER")
                .is_ok_and(|v| v.trim().eq_ignore_ascii_case("true")))
}

#[derive(Clone)]
pub struct HostAdminConfig {
    pub enabled: bool,
    pub running_in_docker: bool,
    pub allowed_user_ids: HashSet<u64>,
    pub allowed_containers: HashSet<String>,
    pub dns_domain: Option<String>,
    pub cloudflare_api_token: Option<String>,
    pub cloudflare_zone_id: Option<String>,
    pub n8n_dns_webhook_url: Option<String>,
    pub n8n_dns_webhook_token: Option<String>,
    pub n8n_dns_timeout_seconds: u64,
    pub teamspeak_panel_enabled: bool,
    pub teamspeak_discord_channel_id: Option<u64>,
    pub teamspeak_panel_message_id: Option<u64>,
}

impl std::fmt::Debug for HostAdminConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostAdminConfig")
            .field("enabled", &self.enabled)
            .field("running_in_docker", &self.running_in_docker)
            .field("allowed_user_count", &self.allowed_user_ids.len())
            .field("allowed_containers", &self.allowed_containers)
            .field(
                "cloudflare_configured",
                &(self.cloudflare_api_token.is_some() && self.cloudflare_zone_id.is_some()),
            )
            .field(
                "n8n_configured",
                &(self.n8n_dns_webhook_url.is_some() && self.n8n_dns_webhook_token.is_some()),
            )
            .field("teamspeak_panel_enabled", &self.teamspeak_panel_enabled)
            .finish_non_exhaustive()
    }
}

impl Default for HostAdminConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            running_in_docker: detect_container_runtime(),
            allowed_user_ids: HashSet::new(),
            allowed_containers: HashSet::new(),
            dns_domain: None,
            cloudflare_api_token: None,
            cloudflare_zone_id: None,
            n8n_dns_webhook_url: None,
            n8n_dns_webhook_token: None,
            n8n_dns_timeout_seconds: 120,
            teamspeak_panel_enabled: false,
            teamspeak_discord_channel_id: None,
            teamspeak_panel_message_id: None,
        }
    }
}

impl HostAdminConfig {
    #[must_use]
    pub fn from_map(source: &HashMap<String, String>) -> Self {
        let enabled = parse_bool(source.get("HOST_ADMIN_ENABLED"));
        let running_in_docker = detect_container_runtime();
        let allowed_user_ids = parse_snowflake_set(source.get("HOST_ADMIN_ALLOWED_USER_IDS"));

        let allowed_containers: HashSet<String> = parse_csv(source.get("ALLOWED_CONTAINERS"))
            .into_iter()
            .filter(|name| is_valid_container_name(name))
            .collect();

        let dns_domain = non_empty(source.get("DNS_DOMAIN"));
        let cloudflare_api_token = non_empty(source.get("CLOUDFLARE_API_TOKEN"));
        let cloudflare_zone_id = non_empty(source.get("CLOUDFLARE_ZONE_ID"));

        let n8n_dns_webhook_url = non_empty(source.get("N8N_DNS_WEBHOOK_URL"));
        let n8n_dns_webhook_token = non_empty(source.get("N8N_DNS_WEBHOOK_TOKEN"));
        let n8n_dns_timeout_seconds = source
            .get("N8N_DNS_TIMEOUT_SECONDS")
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&secs| (10..=600).contains(&secs))
            .unwrap_or(120);

        let teamspeak_panel_enabled = source
            .get("TEAMSPEAK_PANEL_ENABLED")
            .or_else(|| source.get("TEAMSPEAK_ENABLED"))
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
        let teamspeak_discord_channel_id =
            parse_snowflake(source.get("TEAMSPEAK_DISCORD_CHANNEL_ID"));
        let teamspeak_panel_message_id = parse_snowflake(source.get("TEAMSPEAK_PANEL_MESSAGE_ID"));

        Self {
            enabled,
            running_in_docker,
            allowed_user_ids,
            allowed_containers,
            dns_domain,
            cloudflare_api_token,
            cloudflare_zone_id,
            n8n_dns_webhook_url,
            n8n_dns_webhook_token,
            n8n_dns_timeout_seconds,
            teamspeak_panel_enabled,
            teamspeak_discord_channel_id,
            teamspeak_panel_message_id,
        }
    }

    #[must_use]
    pub fn from_process() -> Self {
        let map: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&map)
    }

    #[must_use]
    pub fn is_container_allowed(&self, name: &str) -> bool {
        is_valid_container_name(name) && self.allowed_containers.contains(name)
    }
}

fn non_empty(raw: Option<&String>) -> Option<String> {
    raw.map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

fn parse_bool(raw: Option<&String>) -> bool {
    raw.is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn parse_csv(raw: Option<&String>) -> Vec<String> {
    raw.map_or_default(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    })
}

fn parse_snowflake(raw: Option<&String>) -> Option<u64> {
    let text = raw?.trim();
    if !(17..=20).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().filter(|&v| v > 0)
}

fn parse_snowflake_set(raw: Option<&String>) -> HashSet<u64> {
    raw.map_or_default(|s| {
        s.split(',')
            .filter_map(|part| {
                let trimmed = part.trim();
                if (17..=20).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit())
                {
                    trimmed.parse::<u64>().ok().filter(|&v| v > 0)
                } else {
                    None
                }
            })
            .collect()
    })
}
