use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::json;

use crate::app::AppState;
use crate::infrastructure::diagnostics::probes::{SystemProber, discover_child_processes};
use crate::infrastructure::diagnostics::types::{
    DiagnosticsSnapshot, HttpTelemetrySnapshot, MeasurementSource, MetricsHistoryPoint,
    StructuredLogEntry, SubsystemHealth, SubsystemHealthStatus, WorkerProcessInfo,
    WsTelemetrySnapshot,
};
use crate::infrastructure::observability::{build_git_sha, spawn_supervised_task};

/// Bounded ring-buffer retention limits tuned for Raspberry Pi 5 ARM64 low memory overhead.
pub const MAX_HISTORY_POINTS: usize = 120; // 10 minutes at 5 s interval
pub const MAX_LOG_ENTRIES: usize = 200;
const MAX_LATENCY_SAMPLES: usize = 256;
const SAMPLER_INTERVAL: Duration = Duration::from_secs(5);

struct LatencyWindow {
    samples: VecDeque<f64>,
    sum_ms: f64,
    last_rps_at: Instant,
    last_rps_count: u64,
    current_rps: f64,
}

impl LatencyWindow {
    fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_LATENCY_SAMPLES),
            sum_ms: 0.0,
            last_rps_at: Instant::now(),
            last_rps_count: 0,
            current_rps: 0.0,
        }
    }

    fn record(&mut self, duration_ms: f64) {
        if self.samples.len() == MAX_LATENCY_SAMPLES
            && let Some(oldest) = self.samples.pop_front()
        {
            self.sum_ms = (self.sum_ms - oldest).max(0.0);
        }
        self.samples.push_back(duration_ms);
        self.sum_ms += duration_ms;
    }

    fn refresh_rps(&mut self, total_requests: u64) -> f64 {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_rps_at).as_secs_f64();
        if elapsed >= 1.0 {
            let delta = total_requests.saturating_sub(self.last_rps_count);
            #[allow(clippy::cast_precision_loss)]
            let rps = delta as f64 / elapsed;
            self.current_rps = (rps * 100.0).round() / 100.0;
            self.last_rps_at = now;
            self.last_rps_count = total_requests;
        }
        self.current_rps
    }

    fn stats(&self) -> (f64, f64) {
        if self.samples.is_empty() {
            return (0.0, 0.0);
        }
        #[allow(clippy::cast_precision_loss)]
        let avg = self.sum_ms / self.samples.len() as f64;
        let mut sorted: Vec<f64> = self.samples.iter().copied().collect();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let idx = ((sorted.len() as f64 * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        let p95 = sorted[idx];
        ((avg * 100.0).round() / 100.0, (p95 * 100.0).round() / 100.0)
    }
}

struct InnerDiagnostics {
    prober: SystemProber,
    http_total: AtomicU64,
    http_in_flight: AtomicU64,
    http_4xx: AtomicU64,
    http_5xx: AtomicU64,
    http_latency: Mutex<LatencyWindow>,
    ws_active: AtomicU64,
    ws_total: AtomicU64,
    ws_messages_sent: AtomicU64,
    ws_lagged_drops: AtomicU64,
    ts_reconnects: AtomicU64,
    subsystem_errors: RwLock<HashMap<String, u64>>,
    history: RwLock<VecDeque<MetricsHistoryPoint>>,
    logs: RwLock<VecDeque<StructuredLogEntry>>,
    next_log_id: AtomicU64,
}

/// Centralized global observability and system diagnostics service.
///
/// Independent of the Voice Engine: inspects Voice Engine strictly read-only through
/// its public interfaces while tracking system resources, HTTP/WS telemetry, subsystem
/// health, child processes, bounded metric history, and sanitized structured logs.
#[derive(Clone)]
pub struct DiagnosticsService {
    inner: Arc<InnerDiagnostics>,
}

impl Default for DiagnosticsService {
    fn default() -> Self {
        Self::new()
    }
}

impl DiagnosticsService {
    #[must_use]
    pub fn new() -> Self {
        let svc = Self {
            inner: Arc::new(InnerDiagnostics {
                prober: SystemProber::new(),
                http_total: AtomicU64::new(0),
                http_in_flight: AtomicU64::new(0),
                http_4xx: AtomicU64::new(0),
                http_5xx: AtomicU64::new(0),
                http_latency: Mutex::new(LatencyWindow::new()),
                ws_active: AtomicU64::new(0),
                ws_total: AtomicU64::new(0),
                ws_messages_sent: AtomicU64::new(0),
                ws_lagged_drops: AtomicU64::new(0),
                ts_reconnects: AtomicU64::new(0),
                subsystem_errors: RwLock::new(HashMap::new()),
                history: RwLock::new(VecDeque::with_capacity(MAX_HISTORY_POINTS)),
                logs: RwLock::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)),
                next_log_id: AtomicU64::new(1),
            }),
        };
        svc.record_log(
            "INFO",
            "system",
            None,
            "Camada global de observabilidade e diagnóstico inicializada",
            Some(json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "version": env!("CARGO_PKG_VERSION"),
            })),
        );
        svc
    }

    pub fn http_request_started(&self) {
        self.inner.http_in_flight.fetch_add(1, Ordering::Relaxed);
    }

    pub fn http_request_finished(
        &self,
        status_code: u16,
        duration_ms: f64,
        method: &str,
        path: &str,
        correlation_id: &str,
    ) {
        let prev_in_flight = self.inner.http_in_flight.load(Ordering::Relaxed);
        if prev_in_flight > 0 {
            self.inner.http_in_flight.fetch_sub(1, Ordering::Relaxed);
        }
        let total = self.inner.http_total.fetch_add(1, Ordering::Relaxed) + 1;

        if (400..500).contains(&status_code) {
            self.inner.http_4xx.fetch_add(1, Ordering::Relaxed);
        } else if status_code >= 500 {
            self.inner.http_5xx.fetch_add(1, Ordering::Relaxed);
            self.record_subsystem_error("http");
            self.record_log(
                "ERROR",
                "http",
                Some(correlation_id.to_owned()),
                format!("{method} {path} -> HTTP {status_code}"),
                Some(json!({
                    "method": method,
                    "path": sanitize_text(path),
                    "status": status_code,
                    "durationMs": (duration_ms * 100.0).round() / 100.0,
                })),
            );
        }

        let mut win = self
            .inner
            .http_latency
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        win.record(duration_ms);
        let _ = win.refresh_rps(total);
    }

    #[must_use]
    pub fn ws_client_connected(&self) -> WsClientGuard {
        self.inner.ws_active.fetch_add(1, Ordering::Relaxed);
        self.inner.ws_total.fetch_add(1, Ordering::Relaxed);
        WsClientGuard {
            inner: Arc::clone(&self.inner),
        }
    }

    pub fn ws_message_sent(&self) {
        self.inner.ws_messages_sent.fetch_add(1, Ordering::Relaxed);
    }

    pub fn ws_lagged(&self, skipped: u64) {
        self.inner
            .ws_lagged_drops
            .fetch_add(skipped, Ordering::Relaxed);
        self.record_subsystem_error("websocket");
        self.record_log(
            "WARN",
            "websocket",
            None,
            format!("Cliente WebSocket lento perdeu {skipped} mensagens"),
            Some(json!({ "skipped": skipped })),
        );
    }

    pub fn record_teamspeak_reconnect(&self) {
        self.inner.ts_reconnects.fetch_add(1, Ordering::Relaxed);
        self.record_log(
            "INFO",
            "teamspeak",
            None,
            "Reconexão TeamSpeak registrada",
            None,
        );
    }

    pub fn record_subsystem_error(&self, subsystem_id: &str) {
        let mut guard = self
            .inner
            .subsystem_errors
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard.entry(subsystem_id.to_owned()).or_insert(0) += 1;
    }

    #[must_use]
    pub fn subsystem_error_count(&self, subsystem_id: &str) -> u64 {
        self.inner
            .subsystem_errors
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(subsystem_id)
            .copied()
            .unwrap_or(0)
    }

    /// Appends a sanitized structured log entry to the bounded diagnostic ring buffer.
    pub fn record_log(
        &self,
        level: &str,
        category: &str,
        correlation_id: Option<String>,
        message: impl Into<String>,
        metadata: Option<serde_json::Value>,
    ) {
        let id = self.inner.next_log_id.fetch_add(1, Ordering::Relaxed);
        let entry = StructuredLogEntry {
            id,
            timestamp: Utc::now().to_rfc3339(),
            level: level.to_ascii_uppercase(),
            category: category.to_ascii_lowercase(),
            correlation_id,
            message: sanitize_text(&message.into()),
            metadata: metadata.map(sanitize_json),
        };
        let mut guard = self
            .inner
            .logs
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_LOG_ENTRIES {
            guard.pop_front();
        }
        guard.push_back(entry);
    }

    #[must_use]
    pub fn http_snapshot(&self) -> HttpTelemetrySnapshot {
        let total = self.inner.http_total.load(Ordering::Relaxed);
        let (avg_latency_ms, p95_latency_ms, requests_per_sec) = {
            let mut win = self
                .inner
                .http_latency
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let rps = win.refresh_rps(total);
            let (avg, p95) = win.stats();
            (avg, p95, rps)
        };
        HttpTelemetrySnapshot {
            total_requests: total,
            in_flight: self.inner.http_in_flight.load(Ordering::Relaxed),
            error_4xx: self.inner.http_4xx.load(Ordering::Relaxed),
            error_5xx: self.inner.http_5xx.load(Ordering::Relaxed),
            avg_latency_ms,
            p95_latency_ms,
            requests_per_sec,
        }
    }

    #[must_use]
    pub fn ws_snapshot(&self) -> WsTelemetrySnapshot {
        WsTelemetrySnapshot {
            active_clients: self.inner.ws_active.load(Ordering::Relaxed),
            total_connections: self.inner.ws_total.load(Ordering::Relaxed),
            messages_sent: self.inner.ws_messages_sent.load(Ordering::Relaxed),
            lagged_drops: self.inner.ws_lagged_drops.load(Ordering::Relaxed),
        }
    }

    #[must_use]
    pub fn history(&self, limit: usize) -> Vec<MetricsHistoryPoint> {
        let guard = self
            .inner
            .history
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let take = limit.clamp(1, MAX_HISTORY_POINTS);
        let skip = guard.len().saturating_sub(take);
        guard.iter().skip(skip).cloned().collect()
    }

    #[must_use]
    pub fn logs(
        &self,
        level: Option<&str>,
        category: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> Vec<StructuredLogEntry> {
        let guard = self
            .inner
            .logs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let level_filter = level.map(str::trim).filter(|s| !s.is_empty());
        let category_filter = category.map(str::trim).filter(|s| !s.is_empty());
        let q_lower = query
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let cap = limit.clamp(1, MAX_LOG_ENTRIES);

        guard
            .iter()
            .rev()
            .filter(|entry| {
                if let Some(lvl) = level_filter
                    && !entry.level.eq_ignore_ascii_case(lvl)
                {
                    return false;
                }
                if let Some(cat) = category_filter
                    && !entry.category.eq_ignore_ascii_case(cat)
                {
                    return false;
                }
                if let Some(q) = &q_lower {
                    let in_msg = entry.message.to_ascii_lowercase().contains(q);
                    let in_corr = entry
                        .correlation_id
                        .as_deref()
                        .is_some_and(|c| c.to_ascii_lowercase().contains(q));
                    let in_cat = entry.category.to_ascii_lowercase().contains(q);
                    if !in_msg && !in_corr && !in_cat {
                        return false;
                    }
                }
                true
            })
            .take(cap)
            .cloned()
            .collect()
    }

    /// Collects a full real-time diagnostic snapshot across all subsystems without mutating
    /// or blocking any media, `TeamSpeak`, or Voice Engine pipeline.
    #[must_use]
    pub fn collect_snapshot(&self, state: &AppState) -> DiagnosticsSnapshot {
        let checked_at = Utc::now().to_rfc3339();
        let system = self.inner.prober.sample(
            &state.capabilities,
            &state.env.storage.data_root,
            &state.env.storage.database_file,
        );
        let http = self.http_snapshot();
        let websocket = self.ws_snapshot();

        let subsystems = self.collect_subsystems(state, &checked_at, &http, &websocket);
        let workers = collect_workers(state);

        let overall_status = compute_overall_status(&subsystems);
        let history_points_retained = self
            .inner
            .history
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        let logs_retained = self
            .inner
            .logs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();

        DiagnosticsSnapshot {
            generated_at: checked_at,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            build_git_sha: build_git_sha(),
            overall_status,
            system,
            http,
            websocket,
            subsystems,
            workers,
            history_points_retained,
            logs_retained,
        }
    }

    fn record_sample_point(&self, state: &AppState) -> MetricsHistoryPoint {
        let system = self.inner.prober.sample(
            &state.capabilities,
            &state.env.storage.data_root,
            &state.env.storage.database_file,
        );
        let http = self.http_snapshot();
        let ws = self.ws_snapshot();
        let queue_depth = state.queue.count().unwrap_or(0);

        let point = MetricsHistoryPoint {
            timestamp: Utc::now().to_rfc3339(),
            uptime_seconds: system.uptime_seconds.value.unwrap_or(0),
            cpu_usage_percent: system.cpu_usage_percent.value,
            memory_used_bytes: system.memory_used_bytes.value,
            process_rss_bytes: system.process_rss_bytes.value,
            cpu_temperature_celsius: system.cpu_temperature_celsius.value,
            http_requests_per_sec: http.requests_per_sec,
            http_avg_latency_ms: http.avg_latency_ms,
            ws_active_clients: ws.active_clients,
            queue_depth,
            rx_bytes_per_sec: system.network.rx_bytes_per_sec.value,
            tx_bytes_per_sec: system.network.tx_bytes_per_sec.value,
        };

        let mut guard = self
            .inner
            .history
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= MAX_HISTORY_POINTS {
            guard.pop_front();
        }
        guard.push_back(point.clone());
        point
    }

    /// Starts the low-overhead 5-second background sampler supervised by `spawn_supervised_task`.
    /// Broadcasts `diagnostics.tick` over WebSocket only when at least one client is listening.
    pub fn spawn_sampler(state: AppState) {
        spawn_supervised_task("diagnostics-sampler", async move {
            let mut interval = tokio::time::interval(SAMPLER_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let point = state.diagnostics.record_sample_point(&state);
                if state.ws_hub.receiver_count() > 0 {
                    state.broadcast("diagnostics.tick", json!({ "point": point }));
                }
            }
        });
    }

    #[allow(clippy::too_many_lines)]
    fn collect_subsystems(
        &self,
        state: &AppState,
        checked_at: &str,
        http: &HttpTelemetrySnapshot,
        websocket: &WsTelemetrySnapshot,
    ) -> Vec<SubsystemHealth> {
        let mut list = Vec::with_capacity(9);

        // 1. SQLite
        let db_start = Instant::now();
        let db_ok = state.db.is_ready();
        let db_ms = (db_start.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
        list.push(SubsystemHealth {
            id: "sqlite".to_owned(),
            name: "SQLite".to_owned(),
            category: "storage".to_owned(),
            status: if db_ok {
                SubsystemHealthStatus::Healthy
            } else {
                SubsystemHealthStatus::Unavailable
            },
            summary: if db_ok {
                format!("WAL pronto (ping {db_ms:.2} ms)")
            } else {
                "Banco de dados indisponível".to_owned()
            },
            latency_ms: Some(db_ms),
            error_count: self.subsystem_error_count("sqlite"),
            details: Some(json!({
                "ready": db_ok,
                "baseline": crate::infrastructure::db::BASELINE_ID,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 2. TeamSpeak
        let ts = state.teamspeak.status();
        let ac_cfg = state.settings.auto_channel();
        let ts_status = if ts.connected {
            SubsystemHealthStatus::Healthy
        } else if ts.error.is_some() {
            SubsystemHealthStatus::Degraded
        } else {
            SubsystemHealthStatus::Unavailable
        };
        let ts_summary = if ts.connected {
            format!(
                "Conectado · canal {}",
                ts.channel_id.as_deref().unwrap_or("padrão")
            )
        } else if let Some(err) = &ts.error {
            format!("Desconectado: {}", sanitize_text(err))
        } else {
            "Desconectado".to_owned()
        };
        list.push(SubsystemHealth {
            id: "teamspeak".to_owned(),
            name: "TeamSpeak 6".to_owned(),
            category: "connectivity".to_owned(),
            status: ts_status,
            summary: ts_summary,
            latency_ms: None,
            error_count: self.subsystem_error_count("teamspeak"),
            details: Some(json!({
                "connected": ts.connected,
                "channelId": ts.channel_id,
                "reconnects": self.inner.ts_reconnects.load(Ordering::Relaxed),
                "autoChannelEnabled": ac_cfg.enabled,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 3. StreamForge / Audio Playback
        let pb = state.playback.status();
        let failed_accel_count = state.failed_accelerators.lock().map_or(0, |g| g.len());
        let pb_summary = match (&pb.current, pb.paused) {
            (Some(item), true) => format!(
                "Pausado: {}",
                item.title.as_deref().unwrap_or("mídia atual")
            ),
            (Some(item), false) => format!(
                "Reproduzindo: {}",
                item.title.as_deref().unwrap_or("mídia atual")
            ),
            (None, _) => "Ocioso (pronto)".to_owned(),
        };
        list.push(SubsystemHealth {
            id: "streamforge_audio".to_owned(),
            name: "StreamForge & Áudio".to_owned(),
            category: "media".to_owned(),
            status: SubsystemHealthStatus::Healthy,
            summary: pb_summary,
            latency_ms: None,
            error_count: self.subsystem_error_count("streamforge_audio"),
            details: Some(json!({
                "playing": pb.current.is_some(),
                "paused": pb.paused,
                "volume": pb.volume,
                "musicVolume": pb.music_volume,
                "progressMs": pb.progress_ms,
                "failedAccelerators": failed_accel_count,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 4. Video / WebRTC Streaming
        let video = state.video_player.status();
        let video_status = if !video.available {
            SubsystemHealthStatus::Disabled
        } else if video.state == crate::domain::video::player::VideoPlayerState::Error {
            SubsystemHealthStatus::Degraded
        } else {
            SubsystemHealthStatus::Healthy
        };
        list.push(SubsystemHealth {
            id: "video_streaming".to_owned(),
            name: "Vídeo & WebRTC".to_owned(),
            category: "media".to_owned(),
            status: video_status,
            summary: if video.available {
                format!(
                    "Estado: {:?} · {} espectadores · {} @ {} fps",
                    video.state, video.viewers, video.resolution, video.fps
                )
            } else {
                "Desativado nas configurações".to_owned()
            },
            latency_ms: None,
            error_count: self.subsystem_error_count("video_streaming"),
            details: Some(json!({
                "state": format!("{:?}", video.state),
                "available": video.available,
                "viewers": video.viewers,
                "resolution": video.resolution,
                "fps": video.fps,
                "bitrateKbps": video.bitrate_kbps,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 5. BitTorrent / DHT (read-only from SQLite + active video torrent metrics)
        let (torrent_sources_count, dht_nodes_count) = state
            .db
            .with_conn(|conn| {
                let sources: i64 = conn
                    .query_row("SELECT COUNT(*) FROM torrent_sources", [], |r| r.get(0))
                    .unwrap_or(0);
                let dht: i64 = conn
                    .query_row("SELECT COUNT(*) FROM dht_nodes", [], |r| r.get(0))
                    .unwrap_or(0);
                Ok((sources, dht))
            })
            .unwrap_or((0, 0));
        let active_torrent = video.torrent.clone();
        let torrent_status = if active_torrent
            .as_ref()
            .is_some_and(|t| t.swarm == "temporarily_unavailable")
        {
            SubsystemHealthStatus::Degraded
        } else {
            SubsystemHealthStatus::Healthy
        };
        list.push(SubsystemHealth {
            id: "torrent".to_owned(),
            name: "BitTorrent & DHT".to_owned(),
            category: "media".to_owned(),
            status: torrent_status,
            summary: match &active_torrent {
                Some(t) => format!(
                    "Swarm {} · {} peers · {} nós DHT",
                    t.swarm, t.peers, dht_nodes_count
                ),
                None => format!(
                    "{torrent_sources_count} fontes registradas · {dht_nodes_count} nós DHT persistidos"
                ),
            },
            latency_ms: None,
            error_count: self.subsystem_error_count("torrent"),
            details: Some(json!({
                "registeredSources": torrent_sources_count,
                "persistedDhtNodes": dht_nodes_count,
                "activeStream": active_torrent,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 6. Unified Media Queue & Prefetch
        let queue_depth = state.queue.count().unwrap_or(0);
        let prefetch = state.prefetch.telemetry();
        list.push(SubsystemHealth {
            id: "queue".to_owned(),
            name: "Fila Unificada & Prefetch".to_owned(),
            category: "media".to_owned(),
            status: SubsystemHealthStatus::Healthy,
            summary: match &prefetch {
                Some(pf) => format!(
                    "{queue_depth} itens na fila · prefetch {} ({})",
                    pf.provider, pf.status
                ),
                None => format!("{queue_depth} itens na fila · prefetch ocioso"),
            },
            latency_ms: None,
            error_count: self.subsystem_error_count("queue"),
            details: Some(json!({
                "depth": queue_depth,
                "prefetch": prefetch,
            })),
            checked_at: checked_at.to_owned(),
        });

        // 7. REST HTTP API
        list.push(SubsystemHealth {
            id: "http".to_owned(),
            name: "API REST".to_owned(),
            category: "interface".to_owned(),
            status: if http.error_5xx > 0 {
                SubsystemHealthStatus::Degraded
            } else {
                SubsystemHealthStatus::Healthy
            },
            summary: format!(
                "{} reqs · p95 {:.1} ms · {} erros 5xx",
                http.total_requests, http.p95_latency_ms, http.error_5xx
            ),
            latency_ms: Some(http.avg_latency_ms),
            error_count: http.error_5xx,
            details: Some(json!(http)),
            checked_at: checked_at.to_owned(),
        });

        // 8. WebSocket Broadcast
        list.push(SubsystemHealth {
            id: "websocket".to_owned(),
            name: "WebSocket".to_owned(),
            category: "interface".to_owned(),
            status: if websocket.lagged_drops > 0 {
                SubsystemHealthStatus::Degraded
            } else {
                SubsystemHealthStatus::Healthy
            },
            summary: format!(
                "{} clientes ativos · {} msgs enviadas · {} descartes",
                websocket.active_clients, websocket.messages_sent, websocket.lagged_drops
            ),
            latency_ms: None,
            error_count: websocket.lagged_drops,
            details: Some(json!(websocket)),
            checked_at: checked_at.to_owned(),
        });

        // 9. Voice Engine (strictly read-only observation through public interfaces)
        let voice_settings = state.voice.repo().get_settings().unwrap_or_default();
        let voice_providers = state.voice.provider_registry().health_snapshot();
        let active_sessions = state.voice.active_sessions().len();
        let operational_count = voice_providers
            .iter()
            .filter(|p| {
                p.state == crate::domain::voice::engine::ProviderLifecycleState::Operational
            })
            .count();
        let voice_status = if !voice_settings.enabled {
            SubsystemHealthStatus::Disabled
        } else if operational_count > 0 {
            SubsystemHealthStatus::Healthy
        } else {
            SubsystemHealthStatus::Degraded
        };
        list.push(SubsystemHealth {
            id: "voice_engine".to_owned(),
            name: "Voice Engine (somente leitura)".to_owned(),
            category: "voice".to_owned(),
            status: voice_status,
            summary: if voice_settings.enabled {
                format!(
                    "Ativo · {operational_count}/{} providers operacionais · {active_sessions} sessões",
                    voice_providers.len()
                )
            } else {
                format!(
                    "Desabilitado · {operational_count}/{} providers prontos",
                    voice_providers.len()
                )
            },
            latency_ms: None,
            error_count: self.subsystem_error_count("voice_engine"),
            details: Some(json!({
                "enabled": voice_settings.enabled,
                "sttProvider": voice_settings.stt_provider,
                "ttsProvider": voice_settings.tts_provider,
                "activeSessions": active_sessions,
                "providersOperational": operational_count,
                "providersTotal": voice_providers.len(),
            })),
            checked_at: checked_at.to_owned(),
        });

        list
    }
}

/// RAII guard that decrements active WebSocket clients when a socket closes.
pub struct WsClientGuard {
    inner: Arc<InnerDiagnostics>,
}

impl Drop for WsClientGuard {
    fn drop(&mut self) {
        let prev = self.inner.ws_active.load(Ordering::Relaxed);
        if prev > 0 {
            self.inner.ws_active.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn collect_workers(state: &AppState) -> Vec<WorkerProcessInfo> {
    let mut workers = Vec::new();

    // Main backend process entry
    workers.push(WorkerProcessInfo {
        id: "main-server".to_owned(),
        name: "soundbot-server".to_owned(),
        kind: "main_process".to_owned(),
        state: "running".to_owned(),
        pid: Some(std::process::id()),
        rss_bytes: None,
        restarts: 0,
        source: MeasurementSource::Measured,
        detail: Some(format!(
            "v{} ({}/{})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        )),
    });

    // Read-only Whisper worker state via Voice Engine public interface
    let whisper_state = state.voice.whisper().engine_state();
    let loaded_model = state.voice.whisper().loaded_model_id();
    workers.push(WorkerProcessInfo {
        id: "whisper-worker".to_owned(),
        name: "Whisper STT Worker".to_owned(),
        kind: "managed_worker".to_owned(),
        state: format!("{whisper_state:?}").to_ascii_lowercase(),
        pid: None,
        rss_bytes: None,
        restarts: 0,
        source: MeasurementSource::Measured,
        detail: loaded_model.map(|m| format!("modelo carregado: {m}")),
    });

    // Linux /proc child process discovery (ffmpeg, yt-dlp, --whisper-worker, piper, etc.)
    workers.extend(discover_child_processes());
    workers
}

fn compute_overall_status(subsystems: &[SubsystemHealth]) -> SubsystemHealthStatus {
    if subsystems
        .iter()
        .any(|s| s.id == "sqlite" && s.status == SubsystemHealthStatus::Unavailable)
    {
        return SubsystemHealthStatus::Unavailable;
    }
    if subsystems
        .iter()
        .any(|s| s.status == SubsystemHealthStatus::Degraded)
    {
        return SubsystemHealthStatus::Degraded;
    }
    SubsystemHealthStatus::Healthy
}

/// Redacts credentials, bearer tokens, API keys, passwords, and cookies from free-form text.
#[must_use]
pub fn sanitize_text(input: &str) -> String {
    let mut out = input.to_owned();
    for marker in [
        "Bearer ",
        "bearer ",
        "api_key=",
        "apikey=",
        "token=",
        "password=",
        "secret=",
        "sid=",
    ] {
        while let Some(idx) = out.find(marker) {
            let start = idx + marker.len();
            let end = out[start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | '"' | '\'' | ','))
                .map_or(out.len(), |offset| start + offset);
            if &out[start..end] == "[REDACTED]" {
                break;
            }
            out.replace_range(start..end, "[REDACTED]");
        }
    }
    out
}

/// Recursively sanitizes JSON metadata objects by masking sensitive keys and string values.
#[must_use]
pub fn sanitize_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(sanitize_text(&s)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sanitize_json).collect())
        }
        serde_json::Value::Object(map) => {
            let cleaned = map
                .into_iter()
                .map(|(k, v)| {
                    let lower = k.to_ascii_lowercase();
                    if lower.contains("secret")
                        || lower.contains("password")
                        || lower.contains("token")
                        || lower.contains("api_key")
                        || lower.contains("apikey")
                        || lower.contains("cookie")
                        || lower.contains("authorization")
                    {
                        (k, serde_json::Value::String("[REDACTED]".to_owned()))
                    } else {
                        (k, sanitize_json(v))
                    }
                })
                .collect();
            serde_json::Value::Object(cleaned)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_secrets_in_text_and_json_metadata() {
        let text = "Authorization: Bearer sk-live-12345 failed for token=abc999&ok=1";
        let sanitized = sanitize_text(text);
        assert!(!sanitized.contains("sk-live-12345"));
        assert!(!sanitized.contains("abc999"));
        assert!(sanitized.contains("[REDACTED]"));

        let meta = sanitize_json(json!({
            "apiKey": "el-secret-key",
            "nested": { "password": "hunter2", "safe": "ok" }
        }));
        assert_eq!(meta["apiKey"], "[REDACTED]");
        assert_eq!(meta["nested"]["password"], "[REDACTED]");
        assert_eq!(meta["nested"]["safe"], "ok");
    }

    #[test]
    fn enforces_bounded_log_ring_buffer_and_filtering() {
        let svc = DiagnosticsService::new();
        for i in 0..250 {
            svc.record_log(
                if i % 2 == 0 { "INFO" } else { "WARN" },
                "http",
                Some(format!("corr-{i}")),
                format!("msg {i}"),
                None,
            );
        }
        let all = svc.logs(None, None, None, 500);
        assert_eq!(all.len(), MAX_LOG_ENTRIES);

        let filtered = svc.logs(Some("WARN"), Some("http"), Some("corr-249"), 10);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].correlation_id.as_deref(), Some("corr-249"));
    }
}
