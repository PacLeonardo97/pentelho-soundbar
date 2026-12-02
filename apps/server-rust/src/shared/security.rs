use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use crate::shared::error::{AppError, AppResult};

/// Returns `true` only if the IP address is globally routable (rejecting private,
/// loopback, link-local, CGNAT 100.64.0.0/10, multicast, unspecified, documentation,
/// broadcast, and IPv4-mapped private IPv6 addresses).
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
    let is_benchmark = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
    let is_ietf_protocol = octets[0] == 192 && octets[1] == 0 && octets[2] == 0;
    let is_reserved_e = octets[0] >= 240;

    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !ip.is_multicast()
        && !ip.is_unspecified()
        && octets[0] != 0
        && !is_cgnat
        && !is_benchmark
        && !is_ietf_protocol
        && !is_reserved_e
}

pub fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let segs = ip.segments();
    let is_unique_local = (segs[0] & 0xfe00) == 0xfc00;
    let is_unicast_link_local = (segs[0] & 0xffc0) == 0xfe80;
    let is_documentation = segs[0] == 0x2001 && segs[1] == 0x0db8;
    let is_nat64_well_known =
        segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0 && segs[3] == 0;

    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !is_unique_local
        && !is_unicast_link_local
        && !is_documentation
        && !is_nat64_well_known
}

/// Ensures `candidate` resolves strictly inside `root`, rejecting `..` traversal
/// and symlinks escaping `root`.
pub fn assert_scoped_path(root: &Path, candidate: &Path) -> AppResult<PathBuf> {
    let base = std::fs::canonicalize(root)
        .map_err(|_| AppError::bad_request("Diretório de armazenamento inválido"))?;

    let parent = candidate
        .parent()
        .ok_or_else(|| AppError::bad_request("Caminho fora do diretório de armazenamento"))?;
    let file_name = candidate
        .file_name()
        .ok_or_else(|| AppError::bad_request("Caminho fora do diretório de armazenamento"))?;

    let canonical_parent = std::fs::canonicalize(parent)
        .map_err(|_| AppError::bad_request("Caminho fora do diretório de armazenamento"))?;
    let checked = canonical_parent.join(file_name);

    if !checked.starts_with(&base) {
        return Err(AppError::bad_request(
            "Caminho fora do diretório de armazenamento",
        ));
    }

    if checked.exists() {
        let canonical_existing = std::fs::canonicalize(&checked)
            .map_err(|_| AppError::bad_request("Caminho fora do diretório de armazenamento"))?;
        if !canonical_existing.starts_with(&base) {
            return Err(AppError::bad_request(
                "Caminho fora do diretório de armazenamento",
            ));
        }
        return Ok(canonical_existing);
    }

    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_and_reserved_ips() {
        for blocked in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.1",
        ] {
            let ip: IpAddr = blocked.parse().expect("valid ip");
            assert!(!is_public_ip(ip), "{blocked} must be blocked");
        }

        for allowed in [
            "93.184.216.34",
            "212.129.33.59",
            "8.8.8.8",
            "2606:4700:4700::1111",
        ] {
            let ip: IpAddr = allowed.parse().expect("valid ip");
            assert!(is_public_ip(ip), "{allowed} must be allowed");
        }
    }
}
