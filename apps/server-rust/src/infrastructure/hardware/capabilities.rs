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
}

mod detection;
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
