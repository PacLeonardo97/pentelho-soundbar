//! Persistent environment facts. Detection is explicit; runtime reads never perform I/O.
use std::{collections::BTreeMap, process::Stdio, time::Duration};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{io::AsyncReadExt, process::Command};

use crate::{
    infrastructure::db::Database,
    shared::error::{AppError, AppResult},
};

const VERSION: i64 = 1;
const MARKER: &str = "registry.snapshot";
const OUTPUT_LIMIT: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityStatus {
    Available,
    Unavailable,
    Unsupported,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capability {
    pub category: String,
    pub key: String,
    pub value: Value,
    pub status: CapabilityStatus,
    pub source: String,
    pub metadata: Value,
}

#[derive(Debug, Clone, Default)]
pub struct HardwareCapabilities {
    entries: BTreeMap<String, Capability>,
}

impl HardwareCapabilities {
    #[cfg(test)]
    pub(crate) fn test_fixture(values: &[(&str, bool)]) -> Self {
        let mut snapshot = Self::default();
        for (key, value) in values {
            snapshot.insert(
                key,
                json!(value),
                if *value {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "fixture",
            );
        }
        snapshot
    }
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> AppResult<Option<T>> {
        self.entries
            .get(key)
            .map(|c| serde_json::from_value(c.value.clone()).map_err(AppError::from))
            .transpose()
    }
    pub fn supports(&self, key: &str) -> bool {
        self.entries.get(key).is_some_and(|c| {
            c.status == CapabilityStatus::Available
                && c.value != Value::Bool(false)
                && !c.value.is_null()
                && c.value.as_array().is_none_or(|v| !v.is_empty())
                && c.value.as_str().is_none_or(|v| !v.is_empty())
        })
    }
    pub fn status(&self, key: &str) -> Option<CapabilityStatus> {
        self.entries.get(key).map(|c| c.status)
    }
    pub fn category(&self, category: &str) -> Vec<&Capability> {
        self.entries
            .values()
            .filter(|c| c.category == category)
            .collect()
    }
    pub fn all(&self) -> Vec<&Capability> {
        self.entries.values().collect()
    }
    fn insert(&mut self, key: &str, value: Value, status: CapabilityStatus, source: &str) {
        self.entries.insert(
            key.into(),
            Capability {
                category: key.split('.').next().unwrap_or(key).into(),
                key: key.into(),
                value,
                status,
                source: source.into(),
                metadata: Value::Null,
            },
        );
    }
    fn fact(&mut self, key: &str, value: Value, source: &str) {
        self.insert(key, value, CapabilityStatus::Available, source);
    }

    pub fn load(db: &Database) -> AppResult<Option<Self>> {
        let rows = db.with_conn(|c| {
            let mut stmt = c.prepare("SELECT capability_key,value_json,status,source,metadata_json,category,schema_version FROM hardware_capabilities")?;
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?)))?.collect::<Result<Vec<_>, _>>()
        })?;
        let mut snapshot = Self::default();
        let mut expected = None;
        for (key, value, status, source, metadata, category, version) in rows {
            if version != VERSION {
                return Ok(None);
            }
            let Ok(value) = serde_json::from_str::<Value>(&value) else {
                return Ok(None);
            };
            if key == MARKER {
                expected = value.get("count").and_then(Value::as_u64);
                continue;
            }
            let status = serde_json::from_value(json!(status))?;
            let metadata = metadata
                .map(|v| serde_json::from_str(&v))
                .transpose()?
                .unwrap_or(Value::Null);
            snapshot.entries.insert(
                key.clone(),
                Capability {
                    category,
                    key,
                    value,
                    status,
                    source,
                    metadata,
                },
            );
        }
        if expected != Some(snapshot.entries.len() as u64) || snapshot.entries.is_empty() {
            return Ok(None);
        }
        Ok(Some(snapshot))
    }

    pub fn persist(&self, db: &Database) -> AppResult<()> {
        if self.entries.is_empty() || self.entries.contains_key(MARKER) {
            return Err(AppError::internal("Invalid capability snapshot"));
        }
        db.with_app_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            tx.execute("DELETE FROM hardware_capabilities", [])?;
            let now = chrono::Utc::now().to_rfc3339();
            for c in self.entries.values() {
                let status = serde_json::to_value(c.status)?;
                tx.execute("INSERT INTO hardware_capabilities(category,capability_key,value_json,status,source,metadata_json,detected_at,updated_at,schema_version) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8)", rusqlite::params![c.category,c.key,c.value.to_string(),status.as_str(),c.source,c.metadata.to_string(),now,VERSION])?;
            }
            tx.execute("INSERT INTO hardware_capabilities(category,capability_key,value_json,status,source,detected_at,updated_at,schema_version) VALUES ('registry',?1,?2,'available','registry',?3,?3,?4)", rusqlite::params![MARKER,json!({"count":self.entries.len()}).to_string(),now,VERSION])?;
            tx.commit()?;
            Ok(())
        })
    }

    pub async fn initialize(
        db: &Database,
        refresh: bool,
        storage: &crate::config::env::StoragePaths,
    ) -> AppResult<Self> {
        Self::initialize_with(db, refresh, || Self::detect(storage)).await
    }

    async fn initialize_with<F, Fut>(db: &Database, refresh: bool, detector: F) -> AppResult<Self>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = AppResult<Self>>,
    {
        if !refresh && let Some(snapshot) = Self::load(db)? {
            tracing::info!(
                count = snapshot.entries.len(),
                "Hardware capabilities loaded from SQLite"
            );
            return Ok(snapshot);
        }
        let start = std::time::Instant::now();
        let snapshot = detector().await?;
        snapshot.persist(db)?;
        tracing::info!(cpu = ?snapshot.get::<serde_json::Value>("cpu.model")?, threads = ?snapshot.get::<serde_json::Value>("cpu.available_threads")?, memory_bytes = ?snapshot.get::<serde_json::Value>("memory.effective_bytes")?, gpus = ?snapshot.get::<serde_json::Value>("gpu.devices")?, validated_encoders = ?snapshot.category("media").iter().filter(|c|c.key.starts_with("media.encoding.") && c.status == CapabilityStatus::Available).map(|c|&c.key).collect::<Vec<_>>(), "Hardware capabilities summary");
        tracing::info!(
            platform = std::env::consts::OS,
            architecture = std::env::consts::ARCH,
            count = snapshot.entries.len(),
            elapsed_ms = start.elapsed().as_millis(),
            available = snapshot
                .entries
                .values()
                .filter(|c| c.status == CapabilityStatus::Available)
                .count(),
            unavailable = snapshot
                .entries
                .values()
                .filter(|c| c.status == CapabilityStatus::Unavailable)
                .count(),
            "Hardware capability detection completed"
        );
        Ok(snapshot)
    }

    async fn detect(storage: &crate::config::env::StoragePaths) -> AppResult<Self> {
        let mut s = Self::default();
        s.fact("os.platform", json!(std::env::consts::OS), "rust");
        s.fact("cpu.architecture", json!(std::env::consts::ARCH), "rust");
        let threads = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .ok();
        s.insert(
            "cpu.available_threads",
            json!(threads),
            if threads.is_some() {
                CapabilityStatus::Available
            } else {
                CapabilityStatus::Unknown
            },
            "rust",
        );
        for key in [
            "cpu.vendor",
            "cpu.model",
            "cpu.physical_cores",
            "cpu.frequency_hz",
            "memory.total_bytes",
            "memory.effective_bytes",
            "os.kernel",
            "os.distribution",
            "gpu.devices",
        ] {
            s.insert(key, Value::Null, CapabilityStatus::Unknown, "platform");
        }
        s.cpu_features();
        #[cfg(target_os = "linux")]
        s.linux_facts();
        s.storage_facts();
        #[cfg(unix)]
        s.sparse_file_fact();
        for (name, path) in [
            ("data", &storage.data_root),
            ("sounds", &storage.sounds_dir),
            ("videos", &storage.videos_dir),
            ("thumbnails", &storage.thumbnails_dir),
            ("identity", &storage.identity_dir),
        ] {
            let writable = probe_writable(path);
            s.insert(
                &format!("storage.directories.{name}.writable"),
                json!(writable),
                if writable {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "temporary file probe",
            );
        }
        #[cfg(unix)]
        s.platform_facts().await;
        #[cfg(target_os = "macos")]
        s.mac_gpu_facts().await;
        #[cfg(target_os = "linux")]
        s.linux_gpu_facts();
        for (key, result) in [
            (
                "network.ipv4.tcp",
                std::net::TcpListener::bind("127.0.0.1:0").map(|_| ()),
            ),
            (
                "network.ipv6.tcp",
                std::net::TcpListener::bind("[::1]:0").map(|_| ()),
            ),
            (
                "network.ipv4.udp",
                std::net::UdpSocket::bind("127.0.0.1:0").map(|_| ()),
            ),
        ] {
            s.insert(
                key,
                json!(result.is_ok()),
                if result.is_ok() {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "socket.bind",
            );
        }
        s.software_facts(&SystemProbe).await;
        if s.supports("software.ffmpeg.version") {
            s.media().await;
            s.validate_decoders().await;
        }
        Ok(s)
    }

    async fn software_facts(&mut self, runner: &impl ProbeRunner) {
        for (tool, flag) in [
            ("ffmpeg", "-version"),
            ("ffprobe", "-version"),
            ("yt-dlp", "--version"),
        ] {
            match runner.run(tool, &[flag]).await {
                Ok(output) => {
                    let key = format!("software.{tool}.version");
                    self.fact(&key, json!(output.lines().next()), "process");
                    self.entries.get_mut(&key).expect("inserted").metadata =
                        json!({"build_details":output});
                    let executable = std::env::var_os("PATH").and_then(|paths| {
                        std::env::split_paths(&paths)
                            .map(|p| {
                                p.join(if cfg!(windows) {
                                    format!("{tool}.exe")
                                } else {
                                    tool.to_owned()
                                })
                            })
                            .find(|p| p.is_file())
                    });
                    self.insert(
                        &format!("software.{tool}.executable"),
                        json!(executable),
                        if executable.is_some() {
                            CapabilityStatus::Available
                        } else {
                            CapabilityStatus::Unknown
                        },
                        "PATH",
                    );
                }
                Err(reason) => {
                    self.insert(
                        &format!("software.{tool}.version"),
                        Value::Null,
                        CapabilityStatus::Unavailable,
                        "process",
                    );
                    self.entries
                        .get_mut(&format!("software.{tool}.version"))
                        .expect("inserted")
                        .metadata = json!({"reason":reason});
                }
            }
        }
    }

    fn cpu_features(&mut self) {
        #[cfg(target_arch = "x86_64")]
        for (name, supported) in [
            ("sse", std::is_x86_feature_detected!("sse")),
            ("sse2", std::is_x86_feature_detected!("sse2")),
            ("sse3", std::is_x86_feature_detected!("sse3")),
            ("ssse3", std::is_x86_feature_detected!("ssse3")),
            ("sse4_1", std::is_x86_feature_detected!("sse4.1")),
            ("sse4_2", std::is_x86_feature_detected!("sse4.2")),
            ("avx", std::is_x86_feature_detected!("avx")),
            ("avx2", std::is_x86_feature_detected!("avx2")),
            ("avx512f", std::is_x86_feature_detected!("avx512f")),
            ("fma", std::is_x86_feature_detected!("fma")),
            ("aes", std::is_x86_feature_detected!("aes")),
        ] {
            self.insert(
                &format!("cpu.features.{name}"),
                json!(supported),
                if supported {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "rust",
            );
        }
        #[cfg(target_arch = "aarch64")]
        for (name, supported) in [
            ("neon", std::arch::is_aarch64_feature_detected!("neon")),
            ("sve", std::arch::is_aarch64_feature_detected!("sve")),
            ("sve2", std::arch::is_aarch64_feature_detected!("sve2")),
            ("crc32", std::arch::is_aarch64_feature_detected!("crc")),
            ("aes", std::arch::is_aarch64_feature_detected!("aes")),
        ] {
            self.insert(
                &format!("cpu.features.{name}"),
                json!(supported),
                if supported {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "rust",
            );
        }
    }

    fn storage_facts(&mut self) {
        let directory = std::env::temp_dir();
        let path = directory.join(format!("soundbot-capabilities-{}", uuid::Uuid::new_v4()));
        let result = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&path);
        self.insert(
            "storage.temporary.writable",
            json!(result.is_ok()),
            if result.is_ok() {
                CapabilityStatus::Available
            } else {
                CapabilityStatus::Unavailable
            },
            "temporary file probe",
        );
        if let Ok(file) = result {
            // Logical extension alone does not prove sparse allocation.
            drop(file);
            if let Err(error) = std::fs::remove_file(&path) {
                tracing::warn!(%error,"Capability probe cleanup failed");
            }
        }
        for key in [
            "storage.filesystem",
            "storage.device_type",
            "storage.sparse_files",
            "storage.memory_mapping",
            "memory.page_size",
            "memory.shared",
            "gpu.compute.cuda",
            "gpu.compute.opencl",
            "gpu.compute.vulkan",
            "gpu.compute.metal",
        ] {
            self.insert(key, Value::Null, CapabilityStatus::Unknown, "platform");
        }
    }

    #[cfg(unix)]
    fn sparse_file_fact(&mut self) {
        use std::os::unix::fs::MetadataExt;
        let path = ProbeFile(
            std::env::temp_dir().join(format!("soundbot-capabilities-{}", uuid::Uuid::new_v4())),
        );
        let result = (|| -> std::io::Result<bool> {
            let file = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path.0)?;
            file.set_len(1024 * 1024)?;
            let metadata = file.metadata()?;
            Ok(metadata.blocks().saturating_mul(512) < metadata.len())
        })();
        if let Ok(sparse) = result {
            self.insert(
                "storage.sparse_files",
                json!(sparse),
                if sparse {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "allocated block probe",
            );
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_gpu_facts(&mut self) {
        if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
            let mut devices = Vec::new();
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("card") || !name[4..].chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let device = entry.path().join("device");
                let read = |field: &str| {
                    std::fs::read_to_string(device.join(field))
                        .ok()
                        .map(|v| v.trim().to_owned())
                };
                let driver = std::fs::read_link(device.join("driver"))
                    .ok()
                    .and_then(|v| v.file_name().map(|n| n.to_string_lossy().into_owned()));
                let accessible = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(std::path::Path::new("/dev/dri").join(&name))
                    .is_ok();
                devices.push(json!({"device":name,"vendor_id":read("vendor"),"device_id":read("device"),"driver":driver,"driver_version":read("driver/module/version"),"dedicated_memory_bytes":read("mem_info_vram_total").and_then(|v|v.parse::<u64>().ok()),"device_accessible":accessible}));
            }
            self.fact("gpu.devices", json!(devices), "sysfs DRM");
        }
    }

    #[cfg(target_os = "macos")]
    async fn mac_gpu_facts(&mut self) {
        if let Ok(output) = run("system_profiler", &["SPDisplaysDataType", "-json"]).await
            && let Ok(value) = serde_json::from_str::<Value>(&output)
            && let Some(devices) = value.get("SPDisplaysDataType").and_then(Value::as_array)
        {
            let devices: Vec<_> = devices.iter().map(|d|json!({"model":d.get("sppci_model"),"vendor":d.get("spdisplays_vendor"),"metal_support":d.get("spdisplays_metal") })).collect();
            self.fact("gpu.devices", json!(devices), "system_profiler");
        }
    }

    #[cfg(unix)]
    async fn platform_facts(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(path) = std::env::temp_dir().to_str()
            && let Ok(filesystem) = run("stat", &["-f", "-c", "%T", path]).await
        {
            self.fact(
                "storage.filesystem",
                json!(filesystem.trim()),
                "stat temporary filesystem",
            );
        }
        #[cfg(unix)]
        if let Ok(value) = run("getconf", &["PAGESIZE"]).await
            && let Ok(size) = value.trim().parse::<u64>()
        {
            self.fact("memory.page_size", json!(size), "getconf");
        }
        #[cfg(target_os = "macos")]
        {
            for (property, key) in [
                ("hw.memsize", "memory.total_bytes"),
                ("hw.physicalcpu", "cpu.physical_cores"),
                ("hw.logicalcpu", "cpu.logical_cores"),
            ] {
                if let Ok(value) = run("sysctl", &["-n", property]).await
                    && let Ok(value) = value.trim().parse::<u64>()
                {
                    self.fact(key, json!(value), "sysctl");
                    if key == "memory.total_bytes" {
                        self.fact("memory.effective_bytes", json!(value), "sysctl");
                    }
                }
            }
            for (property, key) in [
                ("machdep.cpu.brand_string", "cpu.model"),
                ("kern.osrelease", "os.kernel"),
            ] {
                if let Ok(value) = run("sysctl", &["-n", property]).await {
                    self.fact(key, json!(value.trim()), "sysctl");
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_cpu_facts(&mut self) {
        if let Ok(info) = std::fs::read_to_string("/proc/cpuinfo") {
            let logical = info
                .lines()
                .filter_map(|l| l.split_once(':'))
                .filter(|(k, _)| k.trim() == "processor")
                .count();
            if logical > 0 {
                self.fact("cpu.logical_cores", json!(logical), "procfs");
            }
            let physical: std::collections::BTreeSet<_> = info
                .split("\n\n")
                .filter_map(|processor| {
                    let fields: BTreeMap<_, _> = processor
                        .lines()
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.trim(), v.trim()))
                        .collect();
                    Some((
                        fields.get("physical id")?.to_string(),
                        fields.get("core id")?.to_string(),
                    ))
                })
                .collect();
            if !physical.is_empty() {
                self.fact("cpu.physical_cores", json!(physical.len()), "procfs");
            }
            if let Some(features) = info
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| matches!(k.trim(), "Features" | "flags"))
                .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>())
            {
                self.fact("cpu.instruction_extensions", json!(features), "procfs");
            }

            for (field, key) in [("vendor_id", "cpu.vendor"), ("model name", "cpu.model")] {
                if let Some(value) = info
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.trim() == field)
                    .map(|(_, v)| v.trim())
                {
                    self.fact(key, json!(value), "procfs");
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_facts(&mut self) {
        if let Ok(kernel) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
            self.fact("os.kernel", json!(kernel.trim()), "procfs");
        }
        self.linux_cpu_facts();
        if let Ok(mem) = std::fs::read_to_string("/proc/meminfo")
            && let Some(total) = mem
                .lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .and_then(|v| v.checked_mul(1024))
        {
            self.fact("memory.total_bytes", json!(total), "procfs");
            let limit = cgroup_values("memory.max", "memory", "memory.limit_in_bytes")
                .iter()
                .filter_map(|v| parse_memory_limit(v))
                .min();
            self.insert(
                "memory.container_limit_bytes",
                json!(limit),
                if limit.is_some() {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unknown
                },
                "cgroups",
            );
            self.fact(
                "memory.effective_bytes",
                json!(limit.map_or(total, |v| v.min(total))),
                "procfs/cgroup",
            );
        }
        let quotas = cgroup_values("cpu.max", "cpu", "cpu.cfs_quota_us");
        let quota = quotas.iter().filter_map(|v| parse_cpu_limit(v)).min();
        self.insert(
            "cpu.quota_threads",
            json!(quota),
            if quota.is_some() {
                CapabilityStatus::Available
            } else {
                CapabilityStatus::Unknown
            },
            "cgroups",
        );
        if let Some(quota) = quota {
            let threads = self
                .get::<u64>("cpu.available_threads")
                .ok()
                .flatten()
                .unwrap_or(quota);
            self.fact(
                "cpu.available_threads",
                json!(threads.min(quota)),
                "rust/cgroups",
            );
        }
        if let Ok(distribution) = std::fs::read_to_string("/etc/os-release") {
            let fields: BTreeMap<_, _> = distribution
                .lines()
                .filter_map(|l| l.split_once('='))
                .filter(|(k, _)| matches!(*k, "ID" | "VERSION_ID" | "PRETTY_NAME"))
                .map(|(k, v)| (k, v.trim_matches('"')))
                .collect();
            self.fact("os.distribution", json!(fields), "os-release");
        }
        if let Ok(frequency) =
            std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
            && let Ok(khz) = frequency.trim().parse::<u64>()
        {
            self.fact(
                "cpu.maximum_frequency_hz",
                json!(khz.checked_mul(1000)),
                "sysfs",
            );
        }
        let shared = probe_writable(std::path::Path::new("/dev/shm"));
        self.insert(
            "memory.shared",
            json!(shared),
            if shared {
                CapabilityStatus::Available
            } else {
                CapabilityStatus::Unavailable
            },
            "shm file probe",
        );
        self.fact(
            "os.container",
            json!(
                std::path::Path::new("/.dockerenv").exists()
                    || std::path::Path::new("/run/.containerenv").exists()
            ),
            "container marker",
        );
    }

    async fn validate_encoders(&mut self, output: &str, runner: &impl ProbeRunner) {
        for line in output.lines() {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() < 2
                || parts[0].len() != 6
                || !parts[0].starts_with(['V', 'A'])
                || parts[1] == "="
            {
                continue;
            }
            let encoder = parts[1];
            let video = parts[0].starts_with('V');
            let input = if video {
                "color=size=1280x720:rate=24"
            } else {
                "anullsrc=r=48000:cl=stereo"
            };
            let codec_flag = if video { "-c:v" } else { "-c:a" };
            let mut args = vec![
                "-v",
                "error",
                "-nostdin",
                "-filter_threads",
                "1",
                "-filter_complex_threads",
                "1",
                "-f",
                "lavfi",
                "-i",
                input,
                "-t",
                "0.05",
                "-threads",
                "1",
                codec_flag,
                encoder,
            ];
            if encoder == "libx265" {
                args.extend(["-x265-params", "pools=1:frame-threads=1"]);
            }
            if encoder == "libsvtav1" {
                args.extend(["-svtav1-params", "lp=1"]);
            }
            args.extend(["-f", "null", "-"]);
            let result = runner.run("ffmpeg", &args).await;
            let key = format!("media.encoding.{encoder}");
            let codec = line
                .split("(codec ")
                .nth(1)
                .and_then(|v| v.split(')').next())
                .unwrap_or(encoder);
            self.insert(
                &key,
                json!(result.is_ok()),
                if result.is_ok() {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "ffmpeg synthetic encode",
            );
            self.entries.get_mut(&key).expect("inserted").metadata = json!({"compiled":true,"codec":codec,"validation_error":result.err(),"test_width":if video {Some(1280)} else {None},"test_height":if video {Some(720)} else {None},"test_fps":if video {Some(24)} else {None}});
        }
    }

    fn decoder_inventory(&mut self, output: &str) {
        for line in output.lines() {
            let parts: Vec<_> = line.split_whitespace().collect();
            if parts.len() < 2
                || parts[0].len() != 6
                || !parts[0].starts_with(['V', 'A'])
                || parts[1] == "="
            {
                continue;
            }
            let key = format!("media.decoding.{}", parts[1]);
            self.insert(
                &key,
                Value::Null,
                CapabilityStatus::Unknown,
                "ffmpeg compiled decoder",
            );
            self.entries.get_mut(&key).expect("inserted").metadata = json!({"compiled":true,"reason":"Listed decoder requires an operational sample validation"});
        }
    }

    async fn validate_decoders(&mut self) {
        for (codec, encoder) in [
            ("h264", "libx264"),
            ("hevc", "libx265"),
            ("vp8", "libvpx"),
            ("vp9", "libvpx-vp9"),
            ("av1", "libaom-av1"),
            ("mpeg2video", "mpeg2video"),
            ("opus", "libopus"),
            ("aac", "aac"),
            ("mp3", "libmp3lame"),
            ("flac", "flac"),
            ("pcm_s16le", "pcm_s16le"),
        ] {
            if !self.supports(&format!("media.encoding.{encoder}")) {
                continue;
            }
            let sample = ProbeFile(std::env::temp_dir().join(format!(
                "soundbot-capabilities-{}.mkv",
                uuid::Uuid::new_v4()
            )));
            let Some(path) = sample.0.to_str() else {
                continue;
            };
            let audio = matches!(codec, "opus" | "aac" | "mp3" | "flac" | "pcm_s16le");
            let input = if audio {
                "anullsrc=r=48000:cl=stereo"
            } else {
                "color=size=64x64:rate=24"
            };
            let flag = if audio { "-c:a" } else { "-c:v" };
            if run(
                "ffmpeg",
                &[
                    "-v", "error", "-nostdin", "-n", "-f", "lavfi", "-i", input, "-t", "0.05",
                    "-threads", "1", flag, encoder, path,
                ],
            )
            .await
            .is_err()
            {
                continue;
            }
            if !audio {
                self.validate_hw_decoders(codec, path).await;
            }
            let candidates: Vec<_> = self
                .entries
                .values()
                .filter(|c| c.key.starts_with("media.decoding."))
                .map(|c| c.key.trim_start_matches("media.decoding.").to_owned())
                .filter(|name| name == codec || name.starts_with(&format!("{codec}_")))
                .collect();
            for decoder in candidates {
                let result = run(
                    "ffmpeg",
                    &[
                        "-v", "error", "-nostdin", "-threads", "1", flag, &decoder, "-i", path,
                        "-t", "0.05", "-f", "null", "-",
                    ],
                )
                .await;
                let key = format!("media.decoding.{decoder}");
                self.insert(
                    &key,
                    json!(result.is_ok()),
                    if result.is_ok() {
                        CapabilityStatus::Available
                    } else {
                        CapabilityStatus::Unavailable
                    },
                    "ffmpeg synthetic decode",
                );
                self.entries.get_mut(&key).expect("inserted").metadata =
                    json!({"compiled":true,"codec":codec,"validation_error":result.err()});
            }
        }
    }

    async fn validate_hw_decoders(&mut self, codec: &str, path: &str) {
        let accelerators = self
            .get::<Vec<String>>("media.compiled.hwaccels")
            .ok()
            .flatten()
            .unwrap_or_default();
        for (accelerator, format) in [
            ("cuda", "cuda"),
            ("vaapi", "vaapi"),
            ("qsv", "qsv"),
            ("videotoolbox", "videotoolbox_vld"),
            ("vdpau", "vdpau"),
            ("d3d11va", "d3d11"),
            ("vulkan", "vulkan"),
        ] {
            if !accelerators.iter().any(|s| s == accelerator) {
                continue;
            }
            let result = run(
                "ffmpeg",
                &[
                    "-v",
                    "error",
                    "-nostdin",
                    "-threads",
                    "1",
                    "-hwaccel",
                    accelerator,
                    "-hwaccel_output_format",
                    format,
                    "-i",
                    path,
                    "-t",
                    "0.05",
                    "-f",
                    "null",
                    "-",
                ],
            )
            .await;
            let key = format!("media.decoding.{codec}.{accelerator}");
            self.insert(
                &key,
                json!(result.is_ok()),
                if result.is_ok() {
                    CapabilityStatus::Available
                } else {
                    CapabilityStatus::Unavailable
                },
                "ffmpeg synthetic hardware decode",
            );
            self.entries.get_mut(&key).expect("inserted").metadata =
                json!({"compiled":true,"validation_error":result.err()});
        }
    }

    async fn media(&mut self) {
        for name in [
            "buildconf",
            "hwaccels",
            "encoders",
            "decoders",
            "codecs",
            "filters",
            "formats",
            "protocols",
        ] {
            match run("ffmpeg", &["-hide_banner", &format!("-{name}")]).await {
                Ok(output) => {
                    self.fact(
                        &format!("media.compiled.{name}"),
                        json!(
                            output
                                .lines()
                                .map(str::trim)
                                .filter(|l| !l.is_empty())
                                .collect::<Vec<_>>()
                        ),
                        "ffmpeg",
                    );
                    if name == "encoders" {
                        self.validate_encoders(&output, &SystemProbe).await;
                    }
                    if name == "decoders" {
                        self.decoder_inventory(&output);
                    }
                }
                Err(reason) => {
                    self.insert(
                        &format!("media.compiled.{name}"),
                        Value::Null,
                        CapabilityStatus::Error,
                        "ffmpeg",
                    );
                    tracing::warn!(capability = name, error = reason, "FFmpeg inventory failed");
                }
            }
        }
    }
}

trait ProbeRunner {
    fn run<'a>(
        &'a self,
        program: &'a str,
        args: &'a [&'a str],
    ) -> impl std::future::Future<Output = Result<String, String>> + Send + 'a;
}
struct SystemProbe;
impl ProbeRunner for SystemProbe {
    async fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        run(program, args).await
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse_memory_limit(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|v| *v > 0 && *v < (1_u64 << 60))
}
#[cfg(any(target_os = "linux", test))]
fn parse_cpu_limit(value: &str) -> Option<u64> {
    let mut fields = value.split_whitespace();
    let quota = fields.next()?.parse::<u64>().ok()?;
    let period = fields.next()?.parse::<u64>().ok()?;
    if quota == 0 || period == 0 {
        None
    } else {
        Some(quota.div_ceil(period))
    }
}
#[cfg(target_os = "linux")]
fn cgroup_values(v2_file: &str, controller: &str, v1_file: &str) -> Vec<String> {
    let mut paths = vec![(std::path::PathBuf::from("/sys/fs/cgroup"), v2_file)];
    if let Ok(groups) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in groups.lines() {
            let fields: Vec<_> = line.splitn(3, ':').collect();
            if fields.len() != 3 {
                continue;
            }
            let unified = fields[1].is_empty();
            if !unified && !fields[1].split(',').any(|c| c == controller) {
                continue;
            }
            let root = if unified {
                std::path::PathBuf::from("/sys/fs/cgroup")
            } else {
                std::path::PathBuf::from("/sys/fs/cgroup").join(fields[1])
            };
            let relative = fields[2].trim_start_matches('/');
            if std::path::Path::new(relative)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let mut path = root.join(relative);
            loop {
                paths.push((path.clone(), if unified { v2_file } else { v1_file }));
                if path == root || !path.pop() {
                    break;
                }
            }
        }
    }
    paths
        .into_iter()
        .filter_map(|(path, file)| {
            let value = std::fs::read_to_string(path.join(file)).ok()?;
            if file == "cpu.cfs_quota_us" {
                let period = std::fs::read_to_string(path.join("cpu.cfs_period_us")).ok()?;
                Some(format!("{} {}", value.trim(), period.trim()))
            } else {
                Some(value)
            }
        })
        .collect()
}

fn probe_writable(directory: &std::path::Path) -> bool {
    let path = ProbeFile(directory.join(format!("soundbot-capabilities-{}", uuid::Uuid::new_v4())));
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path.0)
        .is_ok()
}

struct ProbeFile(std::path::PathBuf);
impl Drop for ProbeFile {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error,"Capability sample cleanup failed");
        }
    }
}

/// Sequential detector calls bound concurrency to one. Readers drain both pipes,
/// rejecting oversized output; timeout kills and reaps the direct child.
async fn run(program: &str, args: &[&str]) -> Result<String, String> {
    run_with_timeout(program, args, Duration::from_secs(5)).await
}

async fn run_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("stdout unavailable")?;
    let stderr = child.stderr.take().ok_or("stderr unavailable")?;
    let operation = async {
        let read = |stream: Box<dyn tokio::io::AsyncRead + Unpin + Send>| async move {
            let mut bytes = Vec::new();
            stream
                .take(OUTPUT_LIMIT + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|e| e.to_string())?;
            if bytes.len() as u64 > OUTPUT_LIMIT {
                return Err("process output limit exceeded".into());
            }
            Ok::<_, String>(bytes)
        };
        let (out, err) = tokio::try_join!(read(Box::new(stdout)), read(Box::new(stderr)))?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "process exited with {status}: {}",
                String::from_utf8_lossy(&err)
                    .chars()
                    .take(2048)
                    .collect::<String>()
            ));
        }
        Ok(String::from_utf8_lossy(&[out, err].concat()).into_owned())
    };
    match tokio::time::timeout(timeout, operation).await {
        Ok(Ok(output)) => Ok(output),
        result => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            match result {
                Ok(Err(e)) => Err(e),
                _ => Err("process timeout".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> HardwareCapabilities {
        let mut s = HardwareCapabilities::default();
        for (key, value) in [
            ("cpu.architecture", json!("aarch64")),
            ("cpu.available_threads", json!(4)),
            ("memory.effective_bytes", json!(536_870_912)),
            ("test.decimal", json!(1.5)),
            ("test.bool", json!(true)),
            ("test.array", json!([1, "a"])),
            ("test.object", json!({"a":1})),
            ("test.null", Value::Null),
        ] {
            s.fact(key, value, "fixture");
        }
        s.insert(
            "media.encoding.h264_nvenc",
            json!(false),
            CapabilityStatus::Unavailable,
            "synthetic failure",
        );
        s
    }
    #[tokio::test]
    async fn startup_reuses_complete_snapshot_without_detector() {
        let db = Database::open_in_memory().unwrap();
        let s = HardwareCapabilities::initialize_with(&db, false, || async { Ok(fixture()) })
            .await
            .unwrap();
        let loaded = HardwareCapabilities::initialize_with(&db, false, || async {
            panic!("detector executed twice")
        })
        .await
        .unwrap();
        assert_eq!(s.entries.len(), loaded.entries.len());
        assert_eq!(
            loaded.get::<String>("cpu.architecture").unwrap(),
            Some("aarch64".into())
        );
        assert!(!loaded.supports("media.encoding.h264_nvenc"));
        assert!(!loaded.supports("missing"));
        assert_eq!(loaded.get::<Value>("missing").unwrap(), None);
        assert!(loaded.get::<usize>("cpu.architecture").is_err());
        for (key, value) in &s.entries {
            assert_eq!(loaded.get::<Value>(key).unwrap(), Some(value.value.clone()));
        }
    }
    #[tokio::test]
    async fn incomplete_snapshot_is_redetected() {
        let db = Database::open_in_memory().unwrap();
        fixture().persist(&db).unwrap();
        db.with_conn(|c| {
            c.execute(
                "DELETE FROM hardware_capabilities WHERE capability_key=?1",
                [MARKER],
            )
        })
        .unwrap();
        assert!(HardwareCapabilities::load(&db).unwrap().is_none());
        HardwareCapabilities::initialize_with(&db, false, || async { Ok(fixture()) })
            .await
            .unwrap();
        db.with_conn(|c| {
            c.execute(
                "DELETE FROM hardware_capabilities WHERE capability_key='cpu.architecture'",
                [],
            )
        })
        .unwrap();
        assert!(HardwareCapabilities::load(&db).unwrap().is_none());
    }
    #[tokio::test]
    async fn refresh_failure_preserves_previous_snapshot() {
        let db = Database::open_in_memory().unwrap();
        fixture().persist(&db).unwrap();
        assert!(
            HardwareCapabilities::initialize_with(&db, true, || async {
                Err(AppError::internal("detector failure"))
            })
            .await
            .is_err()
        );
        assert_eq!(
            HardwareCapabilities::load(&db)
                .unwrap()
                .unwrap()
                .get::<String>("cpu.architecture")
                .unwrap(),
            Some("aarch64".into())
        );
        let updated = HardwareCapabilities::initialize_with(&db, true, || async {
            let mut s = fixture();
            s.fact("cpu.architecture", json!("x86_64"), "fixture");
            Ok(s)
        })
        .await
        .unwrap();
        assert_eq!(
            updated.get::<String>("cpu.architecture").unwrap(),
            Some("x86_64".into())
        );
    }
    #[test]
    fn failed_transaction_rolls_back_delete_and_insert() {
        let db = Database::open_in_memory().unwrap();
        fixture().persist(&db).unwrap();
        db.with_conn(|c|c.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON hardware_capabilities WHEN NEW.capability_key='registry.snapshot' BEGIN SELECT RAISE(ABORT,'fixture failure'); END;")).unwrap();
        let mut updated = fixture();
        updated.fact("test.new", json!(true), "fixture");
        assert!(updated.persist(&db).is_err());
        assert!(
            !HardwareCapabilities::load(&db)
                .unwrap()
                .unwrap()
                .supports("test.new")
        );
    }
    #[test]
    fn concurrent_readers_share_immutable_snapshot() {
        let snapshot = std::sync::Arc::new(fixture());
        let readers: Vec<_> = (0..8)
            .map(|_| {
                let s = snapshot.clone();
                std::thread::spawn(move || {
                    assert_eq!(s.get::<usize>("cpu.available_threads").unwrap(), Some(4));
                })
            })
            .collect();
        for reader in readers {
            reader.join().unwrap();
        }
    }
    #[tokio::test]
    async fn missing_process_is_unavailable() {
        assert!(run("soundbot-nonexistent-detector", &[]).await.is_err());
    }
    struct FixtureRunner;
    impl ProbeRunner for FixtureRunner {
        fn run(
            &self,
            _program: &str,
            args: &[&str],
        ) -> impl std::future::Future<Output = Result<String, String>> + Send {
            std::future::ready(if args.contains(&"libvpx") {
                Ok(String::new())
            } else {
                Err("fixture: driver not accessible".into())
            })
        }
    }
    #[tokio::test]
    async fn compiled_encoder_without_driver_is_not_available() {
        let mut snapshot = HardwareCapabilities::default();
        snapshot.fact(
            "gpu.devices",
            json!([{"vendor":"fixture","driver":null}]),
            "fixture",
        );
        snapshot.validate_encoders(" V..... h264_nvenc compiled NVIDIA (codec h264)\n V..... libvpx software (codec vp8)",&FixtureRunner).await;
        assert!(!snapshot.supports("media.encoding.h264_nvenc"));
        assert_eq!(
            snapshot.status("media.encoding.h264_nvenc"),
            Some(CapabilityStatus::Unavailable)
        );
        assert!(snapshot.supports("media.encoding.libvpx"));
        assert!(
            snapshot.entries["media.encoding.h264_nvenc"].metadata["compiled"]
                .as_bool()
                .unwrap()
        );
    }
    #[tokio::test]
    async fn missing_dependencies_and_no_gpu_are_valid_facts() {
        let mut snapshot = HardwareCapabilities::default();
        snapshot.fact("gpu.devices", json!([]), "fixture");
        snapshot.software_facts(&FixtureRunner).await;
        for tool in ["ffmpeg", "ffprobe", "yt-dlp"] {
            assert_eq!(
                snapshot.status(&format!("software.{tool}.version")),
                Some(CapabilityStatus::Unavailable)
            );
        }
        assert_eq!(
            snapshot.get::<Vec<Value>>("gpu.devices").unwrap(),
            Some(Vec::new())
        );
    }
    #[tokio::test]
    async fn first_detection_failure_does_not_complete_snapshot() {
        let db = Database::open_in_memory().unwrap();
        assert!(
            HardwareCapabilities::initialize_with(&db, false, || async {
                Err(AppError::internal("fixture failure"))
            })
            .await
            .is_err()
        );
        assert!(HardwareCapabilities::load(&db).unwrap().is_none());
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn process_timeout_is_bounded_and_reaped() {
        let start = std::time::Instant::now();
        assert_eq!(
            run_with_timeout("sleep", &["10"], Duration::from_millis(25))
                .await
                .unwrap_err(),
            "process timeout"
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn output_limit_terminates_noisy_process() {
        let error = run("yes", &[]).await.unwrap_err();
        assert_eq!(error, "process output limit exceeded");
    }
    #[test]
    fn container_limits_are_typed_and_unlimited_is_not_a_number() {
        assert_eq!(parse_memory_limit("536870912\n"), Some(536_870_912));
        assert_eq!(parse_memory_limit("max"), None);
        assert_eq!(parse_cpu_limit("50000 100000"), Some(1));
        assert_eq!(parse_cpu_limit("250000 100000"), Some(3));
        assert_eq!(parse_cpu_limit("max 100000"), None);
        assert_eq!(parse_cpu_limit("-1 100000"), None);
        assert_eq!(parse_cpu_limit("100 0"), None);
    }
}
