//! Platform and media capability detection.
use super::{
    AppResult, CapabilityStatus, HardwareCapabilities, ProbeFile, ProbeRunner, SystemProbe, Value,
    json, probe_writable, run,
};

#[cfg(target_os = "linux")]
use super::{BTreeMap, cgroup_values, parse_cpu_limit, parse_memory_limit};

impl HardwareCapabilities {
    pub(super) async fn detect(storage: &crate::config::env::StoragePaths) -> AppResult<Self> {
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

    pub(super) async fn software_facts(&mut self, runner: &impl ProbeRunner) {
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

    pub(super) fn cpu_features(&mut self) {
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

    pub(super) fn storage_facts(&mut self) {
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
    pub(super) fn sparse_file_fact(&mut self) {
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
    pub(super) fn linux_gpu_facts(&mut self) {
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
    pub(super) async fn mac_gpu_facts(&mut self) {
        if let Ok(output) = run("system_profiler", &["SPDisplaysDataType", "-json"]).await
            && let Ok(value) = serde_json::from_str::<Value>(&output)
            && let Some(devices) = value.get("SPDisplaysDataType").and_then(Value::as_array)
        {
            let devices: Vec<_> = devices.iter().map(|d|json!({"model":d.get("sppci_model"),"vendor":d.get("spdisplays_vendor"),"metal_support":d.get("spdisplays_metal") })).collect();
            self.fact("gpu.devices", json!(devices), "system_profiler");
        }
    }

    #[cfg(unix)]
    pub(super) async fn platform_facts(&mut self) {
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
    pub(super) fn linux_cpu_facts(&mut self) {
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
    pub(super) fn linux_facts(&mut self) {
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

    pub(super) async fn validate_encoders(&mut self, output: &str, runner: &impl ProbeRunner) {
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

    pub(super) fn decoder_inventory(&mut self, output: &str) {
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

    pub(super) async fn validate_decoders(&mut self) {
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

    pub(super) async fn validate_hw_decoders(&mut self, codec: &str, path: &str) {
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

    pub(super) async fn media(&mut self) {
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
