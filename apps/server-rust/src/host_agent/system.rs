//! Host telemetry probes: CPU usage, RAM, thermal temperature, uptime,
//! IPv4/IPv6 network interfaces, default IPv4 gateway, and disk partitions (`df -P -k`).

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use super::contracts::{
    DiskEntry, HostDiskResponse, HostNetworkResponse, HostStatusResponse, MetricScope,
    NetworkAddressEntry,
};
use super::docker::list_containers;

const DISK_TIMEOUT: Duration = Duration::from_secs(8);

#[must_use]
pub fn detect_metric_scope() -> MetricScope {
    if std::path::Path::new("/.dockerenv").exists() {
        MetricScope::Container
    } else {
        MetricScope::Host
    }
}

#[must_use]
pub fn format_bytes_gib(value: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gib = (value as f64) / 1_073_741_824.0;
    format!("{gib:.2} GiB")
}

#[must_use]
pub fn format_kib_gib(kib: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gib = (kib as f64) / 1_048_576.0;
    format!("{gib:.1}")
}

#[must_use]
pub fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    format!("{days}d {hours}h {minutes}m")
}

fn read_proc_stat_cpu() -> Option<(u64, u64)> {
    let content = std::fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let idle = vals[3].saturating_add(vals.get(4).copied().unwrap_or(0));
    let total: u64 = vals.iter().copied().sum();
    Some((total, idle))
}

async fn sample_cpu_percent() -> Option<f64> {
    let first = read_proc_stat_cpu()?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    let second = read_proc_stat_cpu()?;
    let total_delta = second.0.saturating_sub(first.0);
    if total_delta == 0 {
        return None;
    }
    let idle_delta = second.1.saturating_sub(first.1);
    let busy = total_delta.saturating_sub(idle_delta);
    #[allow(clippy::cast_precision_loss)]
    let pct = (busy as f64 / total_delta as f64) * 100.0;
    Some((pct * 10.0).round() / 10.0)
}

fn read_memory_bytes() -> (u64, u64) {
    if let Ok(content) = std::fs::read_to_string("/proc/meminfo") {
        let mut total_kib = 0u64;
        let mut free_kib = 0u64;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kib = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("MemFree:") {
                free_kib = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
            }
        }
        if total_kib > 0 {
            let total = total_kib.saturating_mul(1024);
            let used = total_kib.saturating_sub(free_kib).saturating_mul(1024);
            return (used, total);
        }
    }
    (0, 0)
}

fn read_temperature_celsius() -> Option<f64> {
    let raw = std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp").ok()?;
    let milli = raw.trim().parse::<f64>().ok()?;
    if !milli.is_finite() {
        return None;
    }
    Some(((milli / 1000.0) * 10.0).round() / 10.0)
}

fn read_uptime_seconds() -> u64 {
    if let Ok(raw) = std::fs::read_to_string("/proc/uptime")
        && let Some(first) = raw.split_whitespace().next()
        && let Ok(secs) = first.parse::<f64>()
        && secs.is_finite()
        && secs >= 0.0
    {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        return secs as u64;
    }
    0
}

pub async fn collect_status<S: std::hash::BuildHasher>(
    allowed_containers: &HashSet<String, S>,
    query_docker: bool,
) -> HostStatusResponse {
    let cpu_percent = sample_cpu_percent().await;
    let containers = if query_docker {
        list_containers(allowed_containers).await
    } else {
        super::contracts::HostContainersResponse {
            available: false,
            running: 0,
            total: 0,
            summary: "Indisponível (fora de container Docker)".to_owned(),
            entries: Vec::new(),
        }
    };
    let (memory_used_bytes, memory_total_bytes) = read_memory_bytes();
    let temperature_celsius = read_temperature_celsius();
    let uptime_seconds = read_uptime_seconds();

    let cpu_display = cpu_percent.map_or_else(|| "N/D".to_owned(), |v| format!("{v:.1}%"));
    let memory_display = if memory_total_bytes > 0 {
        format!(
            "{} / {}",
            format_bytes_gib(memory_used_bytes),
            format_bytes_gib(memory_total_bytes)
        )
    } else {
        "N/D".to_owned()
    };
    let temperature_display =
        temperature_celsius.map_or_else(|| "N/D".to_owned(), |v| format!("{v:.1} °C"));
    let uptime_display = if uptime_seconds > 0 {
        format_uptime(uptime_seconds)
    } else {
        "N/D".to_owned()
    };

    HostStatusResponse {
        scope: detect_metric_scope(),
        cpu_percent,
        cpu_display,
        memory_used_bytes,
        memory_total_bytes,
        memory_display,
        temperature_celsius,
        temperature_display,
        uptime_seconds,
        uptime_display,
        docker_available: containers.available,
        containers_running: containers.running,
        containers_total: containers.total,
        containers_summary: containers.summary,
    }
}

#[must_use]
pub fn parse_proc_net_route_gateway(content: &str) -> Option<String> {
    for line in content.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let destination = cols[1];
        let flags = u32::from_str_radix(cols[3], 16).unwrap_or(0);
        if destination == "00000000" && (flags & 2) != 0 {
            let gw_hex = cols[2];
            if gw_hex.len() == 8
                && let Ok(val) = u32::from_str_radix(gw_hex, 16)
            {
                let b = val.to_le_bytes();
                return Some(format!("{}.{}.{}.{} ({})", b[0], b[1], b[2], b[3], cols[0]));
            }
        }
    }
    None
}

async fn read_network_addresses() -> Vec<NetworkAddressEntry> {
    if let Ok(output) = Command::new("ip")
        .args(["-o", "addr", "show"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        let parsed = parse_ip_addr_output(&text);
        if !parsed.is_empty() {
            return parsed;
        }
    }

    if let Ok(output) = Command::new("ifconfig")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        return parse_ifconfig_output(&text);
    }

    Vec::new()
}

#[must_use]
pub fn parse_ip_addr_output(stdout: &str) -> Vec<NetworkAddressEntry> {
    let mut entries = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let iface = parts[1];
        if iface == "lo" {
            continue;
        }
        let family = match parts[2] {
            "inet" => "IPv4",
            "inet6" => "IPv6",
            _ => continue,
        };
        let addr = parts[3].split('/').next().unwrap_or("");
        if addr.is_empty() || addr == "127.0.0.1" || addr == "::1" {
            continue;
        }
        entries.push(NetworkAddressEntry {
            name: iface.to_owned(),
            family: family.to_owned(),
            address: addr.to_owned(),
        });
    }
    entries
}

fn parse_ifconfig_output(stdout: &str) -> Vec<NetworkAddressEntry> {
    let mut entries = Vec::new();
    let mut current_iface = String::new();
    for line in stdout.lines() {
        if !line.starts_with(char::is_whitespace)
            && let Some((name, _)) = line.split_once(':')
        {
            name.trim().clone_into(&mut current_iface);
            continue;
        }
        if current_iface.is_empty() || current_iface.starts_with("lo") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 && (parts[0] == "inet" || parts[0] == "inet6") {
            let addr = parts[1].split('%').next().unwrap_or("");
            if addr == "127.0.0.1" || addr == "::1" {
                continue;
            }
            entries.push(NetworkAddressEntry {
                name: current_iface.clone(),
                family: if parts[0] == "inet" {
                    "IPv4".to_owned()
                } else {
                    "IPv6".to_owned()
                },
                address: addr.to_owned(),
            });
        }
    }
    entries
}

fn read_hostname() -> String {
    if let Ok(raw) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_owned())
}

pub async fn collect_network() -> HostNetworkResponse {
    let addresses = read_network_addresses().await;
    let gateway = std::fs::read_to_string("/proc/net/route")
        .ok()
        .and_then(|content| parse_proc_net_route_gateway(&content))
        .unwrap_or_else(|| "N/D".to_owned());
    HostNetworkResponse {
        scope: detect_metric_scope(),
        hostname: read_hostname(),
        addresses,
        gateway,
    }
}

pub async fn collect_disk(path: Option<&str>) -> Result<HostDiskResponse, String> {
    let mut args = vec!["-P", "-k"];
    if let Some(p) = path {
        if p != "/" {
            return Err("Apenas a consulta da raiz '/' ou listagem geral é permitida.".to_owned());
        }
        args.push(p);
    } else {
        #[cfg(target_os = "linux")]
        args.extend(["-x", "tmpfs", "-x", "devtmpfs"]);
    }

    let child = Command::new("df")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("Falha ao executar df: {err}"))?;

    let output = tokio::time::timeout(DISK_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| "Timeout ao consultar uso de discos.".to_owned())?
        .map_err(|err| format!("Falha ao ler saída do df: {err}"))?;

    if !output.status.success() {
        return Err("Falha ao consultar partições com df.".to_owned());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let entries = parse_df_output(&stdout);

    Ok(HostDiskResponse {
        scope: detect_metric_scope(),
        entries,
    })
}

#[must_use]
pub fn parse_df_output(stdout: &str) -> Vec<DiskEntry> {
    let mut by_mount: HashMap<String, DiskEntry> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let filesystem = cols[0].to_owned();
        if filesystem == "tmpfs" || filesystem == "devtmpfs" {
            continue;
        }
        let total_kib = cols[1].parse::<u64>().unwrap_or(0);
        let used_kib = cols[2].parse::<u64>().unwrap_or(0);
        let available_kib = cols[3].parse::<u64>().unwrap_or(0);
        let percent = cols[4].to_owned();
        let mount = cols[5..].join(" ");
        if !by_mount.contains_key(&mount) {
            order.push(mount.clone());
        }
        by_mount.insert(
            mount.clone(),
            DiskEntry {
                filesystem,
                total_kib,
                used_kib,
                available_kib,
                percent,
                mount,
            },
        );
    }
    order
        .into_iter()
        .filter_map(|m| by_mount.remove(&m))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_net_route_default_gateway() {
        let sample = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
                      eth0\t00000000\t0100A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
        assert_eq!(
            parse_proc_net_route_gateway(sample),
            Some("192.168.0.1 (eth0)".to_owned())
        );
    }

    #[test]
    fn parses_ip_addr_and_skips_loopback() {
        let sample = "1: lo    inet 127.0.0.1/8 scope host lo\n\
                      2: eth0  inet 10.0.0.42/24 brd 10.0.0.255 scope global eth0\n\
                      2: eth0  inet6 2001:db8::10/64 scope global dynamic eth0\n";
        let entries = parse_ip_addr_output(sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].family, "IPv4");
        assert_eq!(entries[0].address, "10.0.0.42");
        assert_eq!(entries[1].family, "IPv6");
        assert_eq!(entries[1].address, "2001:db8::10");
    }

    #[test]
    fn parses_df_output_and_deduplicates_mounts() {
        let sample = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      /dev/mmcblk0p2 60000000 12000000 45000000 22% /\n\
                      tmpfs 4096 0 4096 0% /run\n";
        let entries = parse_df_output(sample);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].mount, "/");
        assert_eq!(entries[0].percent, "22%");
    }
}
