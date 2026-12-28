//! Cloudflare read-only DNS client and n8n authenticated DNS Sync webhook client.
//! Preserves the exact n8n webhook contract (`X-Discord-Controller-Token`, `requestId`,
//! 64 KiB bounded JSON response, 30s cooldown, shared mutex between Discord and Web,
//! and zero automatic retries on uncertain outcome).

use std::net::Ipv6Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::host_agent::contracts::is_valid_shared_secret;

const CLOUDFLARE_API_URL: &str = "https://api.cloudflare.com/client/v4";
const CLOUDFLARE_TIMEOUT: Duration = Duration::from_secs(10);
const N8N_AUTH_HEADER: &str = "X-Discord-Controller-Token";
const N8N_MAX_RESPONSE_BYTES: usize = 64 * 1024;
const N8N_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudflareZone {
    pub id: String,
    pub name: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudflareDnsRecord {
    #[serde(rename = "type")]
    pub record_type: String,
    pub name: String,
    pub content: String,
    pub ttl: u64,
    pub proxiable: Option<bool>,
    pub proxied: Option<bool>,
    pub priority: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CloudflareDnsResponse {
    pub zone: CloudflareZone,
    pub records: Vec<CloudflareDnsRecord>,
}

pub async fn fetch_cloudflare_dns(
    zone_id: &str,
    api_token: &str,
) -> Result<CloudflareDnsResponse, String> {
    let client = reqwest::Client::builder()
        .timeout(CLOUDFLARE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| format!("Falha ao inicializar cliente HTTP: {err}"))?;

    let zone_url = format!("{CLOUDFLARE_API_URL}/zones/{zone_id}");
    let zone_data = cloudflare_get(&client, &zone_url, api_token).await?;
    let zone: CloudflareZone = serde_json::from_value(
        zone_data
            .get("result")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )
    .map_err(|_| "Zona Cloudflare inválida.".to_owned())?;

    let mut records = Vec::new();
    let mut page = 1u32;
    let mut total_pages = 1u32;
    while page <= total_pages {
        let records_url =
            format!("{CLOUDFLARE_API_URL}/zones/{zone_id}/dns_records?page={page}&per_page=100");
        let page_data = cloudflare_get(&client, &records_url, api_token).await?;
        let batch: Vec<CloudflareDnsRecord> = serde_json::from_value(
            page_data
                .get("result")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )
        .map_err(|_| "Registros Cloudflare inválidos.".to_owned())?;
        records.extend(batch);
        #[allow(clippy::cast_possible_truncation)]
        {
            total_pages = page_data
                .get("result_info")
                .and_then(|info| info.get("total_pages"))
                .and_then(serde_json::Value::as_u64)
                .map_or(1, |v| v as u32);
        }
        page += 1;
    }

    Ok(CloudflareDnsResponse { zone, records })
}

async fn cloudflare_get(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<serde_json::Value, String> {
    let resp = client
        .get(url)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|err| format!("Falha de rede na Cloudflare: {err}"))?;

    let status = resp.status();
    let data: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| "Resposta Cloudflare inválida.".to_owned())?;

    let success = data
        .get("success")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if !status.is_success() || !success {
        let errors = data
            .get("errors")
            .and_then(serde_json::Value::as_array)
            .map_or_default(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("message").and_then(serde_json::Value::as_str))
                    .filter(|msg| !msg.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            });
        return Err(if errors.is_empty() {
            format!("HTTP {}", status.as_u16())
        } else {
            errors
        });
    }
    Ok(data)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DnsSyncResultKind {
    Success,
    Error,
    Pending,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DnsSyncOutcome {
    pub request_id: String,
    pub kind: DnsSyncResultKind,
    pub description: String,
    pub updated: Option<bool>,
    pub ipv6: Option<String>,
    pub http_status: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct ValidatedWebhookConfig {
    pub url: url::Url,
    pub token: String,
    pub timeout_seconds: u64,
}

pub fn validate_n8n_webhook_config(
    raw_url: Option<&str>,
    raw_token: Option<&str>,
    timeout_seconds: u64,
) -> Result<ValidatedWebhookConfig, String> {
    let Some(url_str) = raw_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(
            "Configure N8N_DNS_WEBHOOK_URL e N8N_DNS_WEBHOOK_TOKEN (segredo de 32 a 512 caracteres sem espaços)."
                .to_owned(),
        );
    };
    let Some(token) = raw_token.filter(|t| is_valid_shared_secret(t)) else {
        return Err(
            "Configure N8N_DNS_WEBHOOK_URL e N8N_DNS_WEBHOOK_TOKEN (segredo de 32 a 512 caracteres sem espaços)."
                .to_owned(),
        );
    };
    let parsed = url::Url::parse(url_str)
        .map_err(|_| "N8N_DNS_WEBHOOK_URL precisa ser uma URL válida.".to_owned())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.path().contains("/webhook/")
    {
        return Err(
            "Use a URL de produção /webhook/ com HTTP(S), sem credenciais na URL, parâmetros ou fragmento."
                .to_owned(),
        );
    }
    if !(10..=600).contains(&timeout_seconds) {
        return Err("N8N_DNS_TIMEOUT_SECONDS precisa ser um inteiro entre 10 e 600.".to_owned());
    }
    Ok(ValidatedWebhookConfig {
        url: parsed,
        token: token.to_owned(),
        timeout_seconds,
    })
}

struct DnsSyncGate {
    running: bool,
    next_allowed_at: Option<Instant>,
}

/// Shared mutex + 30s cooldown coordinator used by BOTH Discord (`!rasp dns-sync`)
/// and Web (`POST /api/host-admin/dns/sync`).
#[derive(Clone)]
pub struct DnsSyncCoordinator {
    gate: Arc<Mutex<DnsSyncGate>>,
    cooldown: Duration,
}

impl Default for DnsSyncCoordinator {
    fn default() -> Self {
        Self::with_cooldown(N8N_COOLDOWN)
    }
}

impl DnsSyncCoordinator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_cooldown(cooldown: Duration) -> Self {
        Self {
            gate: Arc::new(Mutex::new(DnsSyncGate {
                running: false,
                next_allowed_at: None,
            })),
            cooldown,
        }
    }

    /// Acquires the single-flight lock and verifies the 30-second cooldown.
    pub async fn try_acquire(&self) -> Result<DnsSyncGuard, String> {
        let now = Instant::now();
        let mut guard = self.gate.lock().await;
        if guard.running || guard.next_allowed_at.is_some_and(|until| now < until) {
            return Err(
                "Já existe uma sincronização em andamento ou recente. Aguarde sua conclusão e o intervalo de 30 segundos antes de tentar novamente."
                    .to_owned(),
            );
        }
        guard.running = true;
        guard.next_allowed_at = Some(now + self.cooldown);
        Ok(DnsSyncGuard {
            gate: Arc::clone(&self.gate),
            cooldown: self.cooldown,
        })
    }
}

pub struct DnsSyncGuard {
    gate: Arc<Mutex<DnsSyncGate>>,
    cooldown: Duration,
}

impl DnsSyncGuard {
    pub async fn release(self) {
        let mut guard = self.gate.lock().await;
        let next = Instant::now() + self.cooldown;
        guard.next_allowed_at = Some(
            guard
                .next_allowed_at
                .map_or(next, |existing| existing.max(next)),
        );
        guard.running = false;
    }
}

/// Executes a single authenticated POST to the n8n DNS Sync webhook with bounded 64 KiB
/// response reading and strict contract validation. Never retries automatically.
pub async fn execute_n8n_dns_sync(cfg: &ValidatedWebhookConfig) -> DnsSyncOutcome {
    let request_id = Uuid::new_v4().to_string();
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(cfg.timeout_seconds))
        .build()
    else {
        return DnsSyncOutcome {
            request_id,
            kind: DnsSyncResultKind::Error,
            description: "Falha ao inicializar cliente HTTP para o n8n.".to_owned(),
            updated: None,
            ipv6: None,
            http_status: None,
        };
    };

    let body = serde_json::json!({
        "source": "discord-controller",
        "requestId": request_id,
    });

    let response = match client
        .post(cfg.url.clone())
        .header(N8N_AUTH_HEADER, &cfg.token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            let timed_out = err.is_timeout();
            tracing::error!(
                request_id = %request_id,
                reason = if timed_out { "timeout" } else { "connection_or_read_error" },
                "[DNS-SYNC] n8n webhook request failed"
            );
            return DnsSyncOutcome {
                request_id,
                kind: if timed_out {
                    DnsSyncResultKind::Unknown
                } else {
                    DnsSyncResultKind::Error
                },
                description: if timed_out {
                    format!(
                        "O n8n não concluiu a resposta em {} segundos. O workflow pode continuar executando; confira a execução no n8n antes de repetir.",
                        cfg.timeout_seconds
                    )
                } else {
                    "Não foi possível receber o resultado final. O workflow pode ter iniciado ou terminado; confira as execuções do n8n antes de tentar novamente."
                        .to_owned()
                },
                updated: None,
                ipv6: None,
                http_status: None,
            };
        }
    };

    let status = response.status().as_u16();
    let payload = match read_bounded_json(response, N8N_MAX_RESPONSE_BYTES).await {
        Ok(val) => val,
        Err(ReadBoundedError::TooLarge) => {
            tracing::error!(request_id = %request_id, "[DNS-SYNC] response exceeded 64 KiB cap");
            return DnsSyncOutcome {
                request_id,
                kind: DnsSyncResultKind::Error,
                description: "A resposta final do n8n excedeu o limite de leitura. Não foi possível confirmar o resultado; confira a execução antes de repetir."
                    .to_owned(),
                updated: None,
                ipv6: None,
                http_status: Some(status),
            };
        }
        Err(ReadBoundedError::ReadFailed) => {
            tracing::error!(request_id = %request_id, "[DNS-SYNC] response stream failed");
            return DnsSyncOutcome {
                request_id,
                kind: DnsSyncResultKind::Error,
                description: "Não foi possível receber o resultado final. O workflow pode ter iniciado ou terminado; confira as execuções do n8n antes de tentar novamente."
                    .to_owned(),
                updated: None,
                ipv6: None,
                http_status: Some(status),
            };
        }
    };

    evaluate_n8n_workflow_result(&request_id, status, payload.as_ref(), &[cfg.token.as_str()])
}

enum ReadBoundedError {
    TooLarge,
    ReadFailed,
}

async fn read_bounded_json(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Option<serde_json::Value>, ReadBoundedError> {
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ReadBoundedError::ReadFailed)?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(ReadBoundedError::TooLarge);
        }
        buf.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&buf);
    if text.trim().is_empty() {
        return Ok(None);
    }
    Ok(serde_json::from_str(&text).ok())
}

fn sanitize_public_message(raw: &str, secrets: &[&str]) -> String {
    let mut text = raw.to_owned();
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
    let trimmed = cleaned.trim().chars().take(1500).collect::<String>();
    // Escape basic Discord markdown characters.
    let mut escaped = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if matches!(ch, '`' | '*' | '_' | '~' | '|' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.chars().take(3000).collect()
}

#[must_use]
#[allow(clippy::too_many_lines)]
pub fn evaluate_n8n_workflow_result(
    request_id: &str,
    status: u16,
    payload: Option<&serde_json::Value>,
    secrets: &[&str],
) -> DnsSyncOutcome {
    let item = match payload {
        Some(serde_json::Value::Array(arr)) if arr.len() == 1 => arr.first(),
        other => other,
    };
    let response_obj = item.and_then(|v| v.as_object()).and_then(|obj| {
        obj.get("json")
            .and_then(serde_json::Value::as_object)
            .or(Some(obj))
    });

    let parsed_success = response_obj
        .and_then(|o| o.get("success"))
        .and_then(serde_json::Value::as_bool);
    let parsed_message = response_obj
        .and_then(|o| o.get("message"))
        .and_then(serde_json::Value::as_str)
        .map(|s| sanitize_public_message(s, secrets))
        .filter(|s| !s.is_empty());

    if status == 401 || status == 403 {
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Error,
            description:
                "O n8n recusou a autenticação. Confira a credencial Header Auth e o segredo do bot."
                    .to_owned(),
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    }
    if status == 404 {
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Error,
            description: "Webhook não encontrado. Confira a URL de produção e se o workflow está publicado/ativo."
                .to_owned(),
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    }
    if !(200..300).contains(&status) {
        let desc = if parsed_success == Some(false) {
            parsed_message.unwrap_or_else(|| {
                format!("O n8n retornou HTTP {status}: a sincronização não foi confirmada. Confira a execução no n8n antes de repetir.")
            })
        } else {
            format!(
                "O n8n retornou HTTP {status}: a sincronização não foi confirmada. Confira a execução no n8n antes de repetir."
            )
        };
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Error,
            description: desc,
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    }
    if parsed_success == Some(false) {
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Error,
            description: parsed_message
                .unwrap_or_else(|| "O workflow informou uma falha na sincronização.".to_owned()),
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    }
    if status == 202 {
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Pending,
            description: "O n8n confirmou o recebimento, mas não a conclusão. Confira o nó Respond to Webhook e seu código HTTP."
                .to_owned(),
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    }
    let (Some(true), Some(message)) = (parsed_success, parsed_message) else {
        return DnsSyncOutcome {
            request_id: request_id.to_owned(),
            kind: DnsSyncResultKind::Unknown,
            description: "A resposta não contém success (booleano) e message (texto). Confira o JSON do nó Respond to Webhook e publique o workflow."
                .to_owned(),
            updated: None,
            ipv6: None,
            http_status: Some(status),
        };
    };

    let updated = response_obj
        .and_then(|o| o.get("updated"))
        .and_then(serde_json::Value::as_bool);
    let ipv6 = response_obj
        .and_then(|o| o.get("ipv6"))
        .and_then(serde_json::Value::as_str)
        .filter(|candidate| candidate.parse::<Ipv6Addr>().is_ok())
        .map(ToOwned::to_owned);

    DnsSyncOutcome {
        request_id: request_id.to_owned(),
        kind: DnsSyncResultKind::Success,
        description: message,
        updated,
        ipv6,
        http_status: Some(status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_n8n_webhook_urls_and_tokens() {
        let token = "a".repeat(40);
        assert!(
            validate_n8n_webhook_config(
                Some("https://n8n.example.local/webhook/dns-sync"),
                Some(&token),
                120
            )
            .is_ok()
        );
        // Rejects query string, credentials, non-production path, short token, invalid timeout.
        assert!(
            validate_n8n_webhook_config(
                Some("https://user:pass@n8n.example.local/webhook/dns-sync"),
                Some(&token),
                120
            )
            .is_err()
        );
        assert!(
            validate_n8n_webhook_config(
                Some("https://n8n.example.local/webhook-test/dns-sync"),
                Some(&token),
                120
            )
            .is_err()
        );
        assert!(
            validate_n8n_webhook_config(
                Some("https://n8n.example.local/webhook/dns-sync?x=1"),
                Some(&token),
                120
            )
            .is_err()
        );
        assert!(
            validate_n8n_webhook_config(
                Some("https://n8n.example.local/webhook/dns-sync"),
                Some("short"),
                120
            )
            .is_err()
        );
        assert!(
            validate_n8n_webhook_config(
                Some("https://n8n.example.local/webhook/dns-sync"),
                Some(&token),
                5
            )
            .is_err()
        );
    }

    #[test]
    fn evaluates_n8n_result_variants_and_redacts_secret() {
        let secret = "super-secret-n8n-token-1234567890123456";
        let payload = serde_json::json!([{
            "json": {
                "success": true,
                "updated": false,
                "message": format!("OK sem vazar {secret}"),
                "ipv6": "2001:db8::1"
            }
        }]);
        let res = evaluate_n8n_workflow_result("req-1", 200, Some(&payload), &[secret]);
        assert_eq!(res.kind, DnsSyncResultKind::Success);
        assert_eq!(res.updated, Some(false));
        assert_eq!(res.ipv6.as_deref(), Some("2001:db8::1"));
        assert!(!res.description.contains(secret));
        assert!(res.description.contains("[segredo oculto]"));

        // HTTP 202 is pending, never success.
        let pending = evaluate_n8n_workflow_result("req-2", 202, Some(&payload), &[secret]);
        assert_eq!(pending.kind, DnsSyncResultKind::Pending);

        // HTTP 200 without success/message is unknown, never success.
        let empty = evaluate_n8n_workflow_result("req-3", 200, Some(&serde_json::json!({})), &[]);
        assert_eq!(empty.kind, DnsSyncResultKind::Unknown);
    }

    #[tokio::test]
    async fn enforces_shared_mutex_and_cooldown() {
        let coord = DnsSyncCoordinator::with_cooldown(Duration::from_millis(80));
        let g = coord.try_acquire().await.expect("first acquire");
        assert!(coord.try_acquire().await.is_err());
        g.release().await;
        // Still in cooldown right after release.
        assert!(coord.try_acquire().await.is_err());
        tokio::time::sleep(Duration::from_millis(90)).await;
        let g2 = coord.try_acquire().await.expect("after cooldown");
        g2.release().await;
    }
}
