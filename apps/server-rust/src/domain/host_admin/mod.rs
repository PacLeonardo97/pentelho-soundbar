//! Host Administration domain — single-service orchestration for host telemetry,
//! Docker-only container operations, deny-by-default authorization, 20-second interactive
//! confirmations, Cloudflare DNS, n8n DNS Sync, audit trail, and `TeamSpeak` panel.

pub mod audit;
pub mod authz;
pub mod config;
pub mod confirmation;
pub mod discord_commands;
pub mod dns;
pub mod teamspeak_panel;

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::host_agent::contracts::{
    ContainerAction, ContainerControlResponse, ContainerLogsResponse, HostContainersResponse,
    HostDiskResponse, HostNetworkResponse, HostStatusResponse,
};
use crate::host_agent::docker::{container_logs, control_container, list_containers};
use crate::host_agent::system::{collect_disk, collect_network, collect_status};
use crate::infrastructure::db::Database;

use self::audit::{AuditRecordInput, HostAdminAuditEntry, list_recent_audit, record_audit};
use self::config::HostAdminConfig;
use self::confirmation::ConfirmationManager;
use self::dns::{
    CloudflareDnsResponse, DnsSyncCoordinator, DnsSyncOutcome, execute_n8n_dns_sync,
    fetch_cloudflare_dns, validate_n8n_webhook_config,
};
use self::teamspeak_panel::{TeamSpeakPanelService, TeamSpeakPanelStatus};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct HostAdminOverview {
    pub enabled: bool,
    pub running_in_docker: bool,
    pub docker_available: bool,
    pub allowed_containers: Vec<String>,
    pub cloudflare_configured: bool,
    pub n8n_configured: bool,
    pub teamspeak_panel: TeamSpeakPanelStatus,
}

#[derive(Clone)]
pub struct HostAdminService {
    pub config: Arc<HostAdminConfig>,
    pub confirmations: ConfirmationManager,
    pub dns_sync: DnsSyncCoordinator,
    pub teamspeak_panel: TeamSpeakPanelService,
    db: Database,
}

impl HostAdminService {
    #[must_use]
    pub fn new(db: Database, config: HostAdminConfig) -> Self {
        let teamspeak_panel = TeamSpeakPanelService::new(db.clone(), config.clone());
        Self {
            config: Arc::new(config),
            confirmations: ConfirmationManager::new(),
            dns_sync: DnsSyncCoordinator::new(),
            teamspeak_panel,
            db,
        }
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub async fn overview(&self) -> HostAdminOverview {
        let docker_available = if self.config.enabled && self.config.running_in_docker {
            list_containers(&self.config.allowed_containers)
                .await
                .available
        } else {
            false
        };
        let mut allowed: Vec<String> = self.config.allowed_containers.iter().cloned().collect();
        allowed.sort();
        HostAdminOverview {
            enabled: self.config.enabled,
            running_in_docker: self.config.running_in_docker,
            docker_available,
            allowed_containers: allowed,
            cloudflare_configured: self.config.cloudflare_api_token.is_some()
                && self.config.cloudflare_zone_id.is_some(),
            n8n_configured: self.config.n8n_dns_webhook_url.is_some()
                && self.config.n8n_dns_webhook_token.is_some(),
            teamspeak_panel: self.teamspeak_panel.status(),
        }
    }

    pub fn ensure_enabled(&self) -> Result<(), String> {
        if !self.config.enabled {
            return Err(
                "A administração do host está desativada (HOST_ADMIN_ENABLED=false).".to_owned(),
            );
        }
        Ok(())
    }

    pub fn ensure_docker_runtime(&self) -> Result<(), String> {
        self.ensure_enabled()?;
        if !self.config.running_in_docker {
            return Err(
                "Acesso ao Docker indisponível: este comando só funciona quando a aplicação está rodando em container Docker no servidor."
                    .to_owned(),
            );
        }
        Ok(())
    }

    pub async fn status(&self) -> Result<HostStatusResponse, String> {
        self.ensure_enabled()?;
        let mut status = collect_status(
            &self.config.allowed_containers,
            self.config.running_in_docker,
        )
        .await;
        if !self.config.running_in_docker {
            status.docker_available = false;
            status.containers_running = 0;
            status.containers_total = 0;
            "Indisponível (fora de container Docker)".clone_into(&mut status.containers_summary);
        }
        Ok(status)
    }

    pub async fn network(&self) -> Result<HostNetworkResponse, String> {
        self.ensure_enabled()?;
        Ok(collect_network().await)
    }

    pub async fn disk(&self, path: Option<&str>) -> Result<HostDiskResponse, String> {
        self.ensure_enabled()?;
        collect_disk(path).await
    }

    pub async fn containers(&self) -> Result<HostContainersResponse, String> {
        self.ensure_docker_runtime()?;
        Ok(list_containers(&self.config.allowed_containers).await)
    }

    pub async fn container_logs(
        &self,
        name: &str,
        tail: u16,
    ) -> Result<ContainerLogsResponse, String> {
        self.ensure_docker_runtime()?;
        let mut secrets: Vec<&str> = Vec::new();
        if let Some(ref s) = self.config.cloudflare_api_token {
            secrets.push(s.as_str());
        }
        if let Some(ref s) = self.config.n8n_dns_webhook_token {
            secrets.push(s.as_str());
        }
        container_logs(name, tail, &self.config.allowed_containers, &secrets)
            .await
            .map_err(|err| err.user_message())
    }

    pub async fn control_container(
        &self,
        name: &str,
        action: ContainerAction,
        actor: &str,
        source: &str,
        guild_id: Option<&str>,
        request_id: String,
    ) -> Result<ContainerControlResponse, String> {
        self.ensure_docker_runtime()?;
        let result = control_container(name, action, &self.config.allowed_containers)
            .await
            .map(|()| ContainerControlResponse {
                container: name.to_owned(),
                action,
                ok: true,
                message: format!("Operação `{}` concluída em **{}**.", action.as_str(), name),
                request_id: request_id.clone(),
            })
            .map_err(|err| err.user_message());

        let (outcome, detail) = match &result {
            Ok(resp) => ("success", Some(resp.message.as_str())),
            Err(err) => ("error", Some(err.as_str())),
        };
        let _ = record_audit(
            &self.db,
            &AuditRecordInput {
                request_id: &request_id,
                source,
                actor,
                guild_id,
                action: &format!("docker.{}", action.as_str()),
                target: Some(name),
                outcome,
                detail,
            },
        );
        result
    }

    pub async fn cloudflare_dns(&self) -> Result<CloudflareDnsResponse, String> {
        self.ensure_enabled()?;
        let (Some(zone_id), Some(token)) = (
            self.config.cloudflare_zone_id.as_deref(),
            self.config.cloudflare_api_token.as_deref(),
        ) else {
            return Err(
                "Configure CLOUDFLARE_API_TOKEN e CLOUDFLARE_ZONE_ID no ambiente.".to_owned(),
            );
        };
        fetch_cloudflare_dns(zone_id, token).await
    }

    pub async fn trigger_dns_sync(
        &self,
        actor: &str,
        source: &str,
        guild_id: Option<&str>,
    ) -> Result<DnsSyncOutcome, String> {
        self.ensure_enabled()?;
        let cfg = validate_n8n_webhook_config(
            self.config.n8n_dns_webhook_url.as_deref(),
            self.config.n8n_dns_webhook_token.as_deref(),
            self.config.n8n_dns_timeout_seconds,
        )?;
        let guard = self.dns_sync.try_acquire().await?;
        let outcome = execute_n8n_dns_sync(&cfg).await;
        guard.release().await;

        let kind_str = match outcome.kind {
            dns::DnsSyncResultKind::Success => "success",
            dns::DnsSyncResultKind::Error => "error",
            dns::DnsSyncResultKind::Pending => "pending",
            dns::DnsSyncResultKind::Unknown => "unknown",
        };
        let _ = record_audit(
            &self.db,
            &AuditRecordInput {
                request_id: &outcome.request_id,
                source,
                actor,
                guild_id,
                action: "dns.sync",
                target: self.config.dns_domain.as_deref(),
                outcome: kind_str,
                detail: Some(&outcome.description),
            },
        );
        Ok(outcome)
    }

    pub fn recent_audit(&self, limit: u32) -> Vec<HostAdminAuditEntry> {
        list_recent_audit(&self.db, limit).unwrap_or_default()
    }
}
