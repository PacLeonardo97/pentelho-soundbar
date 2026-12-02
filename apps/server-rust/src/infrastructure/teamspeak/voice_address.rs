use std::net::IpAddr;

use tokio::net::lookup_host;

use crate::shared::error::{AppError, AppResult};

/// Resolves a `TeamSpeak` host/port to a literal IPv4 or IPv6 socket address string,
/// preferring IPv4 over IPv6 (exact parity with `voice-address.ts`).
pub async fn resolve_voice_address(host: &str, port: u16) -> AppResult<String> {
    if port == 0 {
        return Err(AppError::bad_request("TS_PORT deve estar entre 1 e 65535"));
    }

    let trimmed = host.trim();
    let stripped = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);

    if stripped.is_empty()
        || stripped.contains("://")
        || (stripped.contains(':') && stripped.parse::<IpAddr>().is_err())
    {
        return Err(AppError::bad_request(
            "TS_HOST deve conter somente o domínio ou IP, sem protocolo ou porta",
        ));
    }

    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(format_ip_port(ip, port));
    }

    let resolved: Vec<IpAddr> = lookup_host((stripped, port))
        .await
        .map_err(|_| AppError::bad_request("TS_HOST não resolveu para IPv4 nem IPv6"))?
        .map(|addr| addr.ip())
        .collect();

    let selected = resolved
        .iter()
        .copied()
        .find(IpAddr::is_ipv4)
        .or_else(|| resolved.iter().copied().find(IpAddr::is_ipv6))
        .ok_or_else(|| AppError::bad_request("TS_HOST não resolveu para IPv4 nem IPv6"))?;

    Ok(format_ip_port(selected, port))
}

fn format_ip_port(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resolves_ipv4_ipv6_and_rejects_invalid_hosts() {
        assert_eq!(
            resolve_voice_address("192.168.1.10", 9987)
                .await
                .expect("ipv4"),
            "192.168.1.10:9987"
        );
        assert_eq!(
            resolve_voice_address("[::1]", 9987).await.expect("ipv6"),
            "[::1]:9987"
        );
        assert!(
            resolve_voice_address("ts3://example.com", 9987)
                .await
                .is_err()
        );
        assert!(
            resolve_voice_address("example.com:9987", 9987)
                .await
                .is_err()
        );
        assert!(resolve_voice_address("127.0.0.1", 0).await.is_err());
    }
}
