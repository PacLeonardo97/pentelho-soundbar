use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use crate::infrastructure::diagnostics::types::{
    MeasurementSource, MetricValue, NetworkMetricsSnapshot, SystemResourceSnapshot,
    WorkerProcessInfo,
};
use crate::infrastructure::hardware::capabilities::HardwareCapabilities;

#[derive(Debug, Clone, Copy)]
struct CpuSample {
    idle: u64,
    total: u64,
}

#[derive(Debug, Clone, Copy)]
struct NetSample {
    rx_bytes: u64,
    tx_bytes: u64,
    at: Instant,
}

/// Stateful pure-Rust OS resource prober (zero `unsafe`, zero subprocess spawning).
///
/// On Linux / Raspberry Pi 5 ARM64, reads directly from `/proc` and `/sys/class/thermal`.
/// On other platforms (e.g. macOS development), measures what is portable (`std::fs`, uptime)
/// and honestly marks platform-specific sensors as `MeasurementSource::Unavailable`.
#[derive(Debug)]
pub struct SystemProber {
    started_at: Instant,
    prev_cpu: Mutex<Option<CpuSample>>,
    prev_net: Mutex<Option<NetSample>>,
}

impl Default for SystemProber {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProber {
    #[must_use]
    pub fn new() -> Self {
        let initial_cpu = read_linux_proc_stat();
        let initial_net = read_linux_proc_net_dev().map(|(rx, tx, _)| NetSample {
            rx_bytes: rx,
            tx_bytes: tx,
            at: Instant::now(),
        });
        Self {
            started_at: Instant::now(),
            prev_cpu: Mutex::new(initial_cpu),
            prev_net: Mutex::new(initial_net),
        }
    }

    #[must_use]
    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    #[must_use]
    pub fn sample(
        &self,
        capabilities: &HardwareCapabilities,
        data_root: &Path,
        database_file: &Path,
    ) -> SystemResourceSnapshot {
        let cpu_model = capabilities
            .get::<String>("cpu.model")
            .ok()
            .flatten()
            .unwrap_or_else(|| "unknown".to_owned());
        let cpu_cores = capabilities
            .get::<u64>("cpu.available_threads")
            .ok()
            .flatten()
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get() as u64));

        let cpu_usage_percent = self.sample_cpu_percent();
        let load_average_1m = read_linux_loadavg();
        let (memory_total_bytes, memory_used_bytes, memory_available_bytes) =
            read_memory_metrics(capabilities);
        let (process_rss_bytes, process_threads) = read_process_self_status();
        let cpu_temperature_celsius = read_linux_cpu_temperature();
        let data_dir_bytes = measure_dir_size_bounded(data_root, 4, 2_000);
        let database_bytes = measure_file_size(database_file);
        let network = self.sample_network();

        SystemResourceSnapshot {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            cpu_model,
            cpu_cores,
            cpu_usage_percent,
            load_average_1m,
            memory_total_bytes,
            memory_used_bytes,
            memory_available_bytes,
            process_rss_bytes,
            process_threads,
            cpu_temperature_celsius,
            data_dir_bytes,
            database_bytes,
            uptime_seconds: MetricValue::measured(self.uptime_seconds(), "s"),
            network,
        }
    }

    fn sample_cpu_percent(&self) -> MetricValue<f64> {
        let Some(curr) = read_linux_proc_stat() else {
            return MetricValue::unavailable(
                "%",
                "Leitura direta de CPU (/proc/stat) disponível apenas em Linux",
            );
        };
        let mut guard = self
            .prev_cpu
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(prev) = *guard else {
            *guard = Some(curr);
            return MetricValue::unavailable("%", "Aguardando segunda amostra de CPU");
        };
        *guard = Some(curr);

        let total_delta = curr.total.saturating_sub(prev.total);
        let idle_delta = curr.idle.saturating_sub(prev.idle);
        if total_delta == 0 {
            return MetricValue::measured(0.0, "%");
        }
        let busy = total_delta.saturating_sub(idle_delta);
        #[allow(clippy::cast_precision_loss)]
        let pct = ((busy as f64 / total_delta as f64) * 100.0).clamp(0.0, 100.0);
        MetricValue::measured((pct * 10.0).round() / 10.0, "%")
    }

    fn sample_network(&self) -> NetworkMetricsSnapshot {
        let Some((rx_total, tx_total, interfaces)) = read_linux_proc_net_dev() else {
            return NetworkMetricsSnapshot {
                rx_bytes_total: MetricValue::unavailable(
                    "bytes",
                    "Contadores de rede (/proc/net/dev) disponíveis apenas em Linux",
                ),
                tx_bytes_total: MetricValue::unavailable(
                    "bytes",
                    "Contadores de rede (/proc/net/dev) disponíveis apenas em Linux",
                ),
                rx_bytes_per_sec: MetricValue::unavailable(
                    "bytes/s",
                    "Taxa de rede disponível apenas em Linux",
                ),
                tx_bytes_per_sec: MetricValue::unavailable(
                    "bytes/s",
                    "Taxa de rede disponível apenas em Linux",
                ),
                interfaces: Vec::new(),
            };
        };

        let now = Instant::now();
        let mut guard = self
            .prev_net
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (rx_rate, tx_rate) = if let Some(prev) = *guard {
            let elapsed = now.duration_since(prev.at).as_secs_f64();
            if elapsed > 0.05 {
                #[allow(clippy::cast_precision_loss)]
                let rx_bps = rx_total.saturating_sub(prev.rx_bytes) as f64 / elapsed;
                #[allow(clippy::cast_precision_loss)]
                let tx_bps = tx_total.saturating_sub(prev.tx_bytes) as f64 / elapsed;
                (
                    MetricValue::measured((rx_bps * 10.0).round() / 10.0, "bytes/s"),
                    MetricValue::measured((tx_bps * 10.0).round() / 10.0, "bytes/s"),
                )
            } else {
                (
                    MetricValue::unavailable("bytes/s", "Intervalo de amostragem muito curto"),
                    MetricValue::unavailable("bytes/s", "Intervalo de amostragem muito curto"),
                )
            }
        } else {
            (
                MetricValue::unavailable("bytes/s", "Aguardando segunda amostra de rede"),
                MetricValue::unavailable("bytes/s", "Aguardando segunda amostra de rede"),
            )
        };
        *guard = Some(NetSample {
            rx_bytes: rx_total,
            tx_bytes: tx_total,
            at: now,
        });

        NetworkMetricsSnapshot {
            rx_bytes_total: MetricValue::measured(rx_total, "bytes"),
            tx_bytes_total: MetricValue::measured(tx_total, "bytes"),
            rx_bytes_per_sec: rx_rate,
            tx_bytes_per_sec: tx_rate,
            interfaces,
        }
    }
}

/// Scans `/proc` on Linux for direct child processes of this backend PID (`ffmpeg`, `yt-dlp`,
/// `--whisper-worker`, `piper`, etc.) without spawning any shell or subprocess.
#[must_use]
pub fn discover_child_processes() -> Vec<WorkerProcessInfo> {
    let my_pid = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };

    let mut children = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        let stat_path = entry.path().join("stat");
        let Ok(stat_raw) = std::fs::read_to_string(&stat_path) else {
            continue;
        };
        let Some((comm, state_char, parent_pid)) = parse_linux_proc_stat_entry(&stat_raw) else {
            continue;
        };
        if parent_pid != my_pid {
            continue;
        }
        let rss_bytes = std::fs::read_to_string(entry.path().join("status"))
            .ok()
            .and_then(|s| parse_kb_field(&s, "VmRSS:"))
            .map(|kb| kb.saturating_mul(1024));
        let cmdline = std::fs::read_to_string(entry.path().join("cmdline"))
            .ok()
            .map(|raw| {
                raw.replace('\0', " ")
                    .trim()
                    .chars()
                    .take(120)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());

        let state = match state_char {
            'R' => "running",
            'S' | 'I' => "sleeping",
            'D' => "disk_sleep",
            'Z' => "zombie",
            'T' => "stopped",
            _ => "unknown",
        };
        children.push(WorkerProcessInfo {
            id: format!("child-{pid}"),
            name: comm,
            kind: "child_process".to_owned(),
            state: state.to_owned(),
            pid: Some(pid),
            rss_bytes,
            restarts: 0,
            source: MeasurementSource::Measured,
            detail: cmdline,
        });
    }
    children
}

fn read_linux_proc_stat() -> Option<CpuSample> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
    parse_proc_stat_cpu_line(&raw)
}

fn parse_proc_stat_cpu_line(raw: &str) -> Option<CpuSample> {
    let first = raw.lines().next()?;
    let mut parts = first.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
    if values.len() < 4 {
        return None;
    }
    let idle = values[3].saturating_add(values.get(4).copied().unwrap_or(0));
    let total: u64 = values.iter().copied().sum();
    Some(CpuSample { idle, total })
}

fn read_linux_loadavg() -> MetricValue<f64> {
    let Ok(raw) = std::fs::read_to_string("/proc/loadavg") else {
        return MetricValue::unavailable(
            "load",
            "Load average (/proc/loadavg) disponível apenas em Linux",
        );
    };
    raw.split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .map_or_else(
            || MetricValue::unavailable("load", "Formato inesperado em /proc/loadavg"),
            |val| MetricValue::measured((val * 100.0).round() / 100.0, "load"),
        )
}

fn read_memory_metrics(
    capabilities: &HardwareCapabilities,
) -> (MetricValue<u64>, MetricValue<u64>, MetricValue<u64>) {
    if let Ok(raw) = std::fs::read_to_string("/proc/meminfo") {
        let total_kb = parse_kb_field(&raw, "MemTotal:");
        let avail_kb =
            parse_kb_field(&raw, "MemAvailable:").or_else(|| parse_kb_field(&raw, "MemFree:"));
        if let (Some(total_kb), Some(avail_kb)) = (total_kb, avail_kb) {
            let total = total_kb.saturating_mul(1024);
            let avail = avail_kb.saturating_mul(1024);
            let used = total.saturating_sub(avail);
            return (
                MetricValue::measured(total, "bytes"),
                MetricValue::measured(used, "bytes"),
                MetricValue::measured(avail, "bytes"),
            );
        }
    }

    let fallback_total = capabilities
        .get::<u64>("memory.effective_bytes")
        .ok()
        .flatten()
        .or_else(|| capabilities.get::<u64>("memory.total_bytes").ok().flatten());

    let total_metric = fallback_total.map_or_else(
        || MetricValue::unavailable("bytes", "Memória total não disponível neste ambiente"),
        |bytes| MetricValue::estimated(bytes, "bytes", "Lido de HardwareCapabilities (snapshot)"),
    );
    (
        total_metric,
        MetricValue::unavailable(
            "bytes",
            "Memória em uso do sistema (/proc/meminfo) disponível apenas em Linux",
        ),
        MetricValue::unavailable(
            "bytes",
            "Memória disponível do sistema (/proc/meminfo) disponível apenas em Linux",
        ),
    )
}

fn read_process_self_status() -> (MetricValue<u64>, MetricValue<u64>) {
    let Ok(raw) = std::fs::read_to_string("/proc/self/status") else {
        return (
            MetricValue::unavailable(
                "bytes",
                "RSS do processo (/proc/self/status) disponível apenas em Linux",
            ),
            MetricValue::unavailable(
                "threads",
                "Contagem de threads (/proc/self/status) disponível apenas em Linux",
            ),
        );
    };
    let rss = parse_kb_field(&raw, "VmRSS:").map_or_else(
        || MetricValue::unavailable("bytes", "Campo VmRSS ausente em /proc/self/status"),
        |kb| MetricValue::measured(kb.saturating_mul(1024), "bytes"),
    );
    let threads = parse_u64_field(&raw, "Threads:").map_or_else(
        || MetricValue::unavailable("threads", "Campo Threads ausente em /proc/self/status"),
        |n| MetricValue::measured(n, "threads"),
    );
    (rss, threads)
}

fn read_linux_cpu_temperature() -> MetricValue<f64> {
    const THERMAL_PATHS: &[&str] = &[
        "/sys/class/thermal/thermal_zone0/temp",
        "/sys/class/hwmon/hwmon0/temp1_input",
    ];
    for path in THERMAL_PATHS {
        if let Ok(raw) = std::fs::read_to_string(path)
            && let Ok(millicelsius) = raw.trim().parse::<f64>()
            && millicelsius > 0.0
        {
            let celsius = if millicelsius > 200.0 {
                millicelsius / 1000.0
            } else {
                millicelsius
            };
            return MetricValue::measured((celsius * 10.0).round() / 10.0, "°C");
        }
    }
    MetricValue::unavailable(
        "°C",
        "Sensor térmico (/sys/class/thermal) indisponível neste ambiente",
    )
}

fn read_linux_proc_net_dev() -> Option<(u64, u64, Vec<String>)> {
    let raw = std::fs::read_to_string("/proc/net/dev").ok()?;
    Some(parse_proc_net_dev(&raw))
}

pub(crate) fn parse_proc_net_dev(raw: &str) -> (u64, u64, Vec<String>) {
    let mut rx_total = 0u64;
    let mut tx_total = 0u64;
    let mut interfaces = Vec::new();
    for line in raw.lines().skip(2) {
        let Some((iface_part, stats_part)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_part.trim();
        if iface.is_empty() || iface == "lo" {
            continue;
        }
        let cols: Vec<u64> = stats_part
            .split_whitespace()
            .filter_map(|v| v.parse::<u64>().ok())
            .collect();
        if cols.len() >= 9 {
            rx_total = rx_total.saturating_add(cols[0]);
            tx_total = tx_total.saturating_add(cols[8]);
            interfaces.push(iface.to_owned());
        }
    }
    (rx_total, tx_total, interfaces)
}

fn measure_file_size(path: &Path) -> MetricValue<u64> {
    match std::fs::metadata(path) {
        Ok(meta) => MetricValue::measured(meta.len(), "bytes"),
        Err(_) => MetricValue::unavailable("bytes", "Arquivo ainda não criado ou em memória"),
    }
}

fn measure_dir_size_bounded(root: &Path, max_depth: usize, max_entries: usize) -> MetricValue<u64> {
    if !root.exists() {
        return MetricValue::unavailable("bytes", "Diretório de dados não encontrado");
    }
    let mut total = 0u64;
    let mut visited = 0usize;
    let mut truncated = false;
    let mut stack = vec![(root.to_path_buf(), 0usize)];

    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > max_entries {
                truncated = true;
                break;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() && depth < max_depth {
                stack.push((entry.path(), depth + 1));
            }
        }
        if truncated {
            break;
        }
    }

    if truncated {
        MetricValue::estimated(
            total,
            "bytes",
            format!("Amostra parcial limitada a {max_entries} arquivos"),
        )
    } else {
        MetricValue::measured(total, "bytes")
    }
}

pub(crate) fn parse_kb_field(raw: &str, prefix: &str) -> Option<u64> {
    raw.lines()
        .find(|line| line.starts_with(prefix))
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|val| val.parse::<u64>().ok())
}

fn parse_u64_field(raw: &str, prefix: &str) -> Option<u64> {
    parse_kb_field(raw, prefix)
}

pub(crate) fn parse_linux_proc_stat_entry(raw: &str) -> Option<(String, char, u32)> {
    let open = raw.find('(')?;
    let close = raw.rfind(')')?;
    if close <= open {
        return None;
    }
    let comm = raw[open + 1..close].to_owned();
    let after = raw[close + 1..].trim();
    let mut parts = after.split_whitespace();
    let state_char = parts.next()?.chars().next()?;
    let ppid = parts.next()?.parse::<u32>().ok()?;
    Some((comm, state_char, ppid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_proc_stat_cpu_and_net_dev() {
        let cpu_raw = "cpu  100 20 30 850 50 0 0 0 0 0\ncpu0 50 10 15 425 25\n";
        let sample = parse_proc_stat_cpu_line(cpu_raw).expect("cpu sample");
        assert_eq!(sample.idle, 900);
        assert_eq!(sample.total, 1050);

        let net_raw = "Inter-|   Receive                                                |  Transmit\n\
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets\n\
    lo: 12345 10 0 0 0 0 0 0 12345 10 0 0 0 0 0 0\n\
  eth0: 50000 40 0 0 0 0 0 0 25000 30 0 0 0 0 0 0\n";
        let (rx, tx, ifaces) = parse_proc_net_dev(net_raw);
        assert_eq!(rx, 50_000);
        assert_eq!(tx, 25_000);
        assert_eq!(ifaces, vec!["eth0".to_owned()]);
    }

    #[test]
    fn parses_proc_stat_child_entry_with_spaces_in_comm() {
        let stat = "1234 (whisper worker) S 42 1234 1234 0 -1 4194304";
        let (comm, state, ppid) = parse_linux_proc_stat_entry(stat).expect("stat");
        assert_eq!(comm, "whisper worker");
        assert_eq!(state, 'S');
        assert_eq!(ppid, 42);
    }
}
