//! Platform-agnostic media distribution contracts and N-consumer fan-out.
//!
//! - **Audio (`AudioDistributor`)**: each registered [`AudioOutputAdapter`] owns an
//!   independent bounded `mpsc` queue (`AUDIO_ADAPTER_QUEUE_CAPACITY` frames) and
//!   supervised async worker. `dispatch_opus_frame` is strictly non-blocking (`try_send`):
//!   a slow or failing consumer drops frames on its own queue without ever stalling the
//!   20 ms playback clock or sibling consumers.
//! - **Video (`VideoDistributor`)**: platform-agnostic registry of [`VideoOutputAdapter`]
//!   instances tracking the current [`VideoSessionInfo`]. New adapters register without
//!   modifying `VideoPlayerService`, and adapters connecting/reconnecting mid-session
//!   attach seamlessly via [`VideoDistributor::reattach_adapter`].

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;

use crate::domain::history::MediaTarget;
use crate::domain::now_playing::NowPlayingService;
use crate::infrastructure::media::webm_stream::LiveWebmStream;
use crate::infrastructure::media::webrtc_publisher::WebRtcPublisher;

/// Per-adapter bounded audio queue (~320 ms at 20 ms/frame).
/// Caps memory per consumer on Raspberry Pi 5 and isolates slow adapters via backpressure.
pub const AUDIO_ADAPTER_QUEUE_CAPACITY: usize = 16;

/// Output adapter receiving 20 ms 48 kHz stereo Opus frames from the platform-agnostic
/// audio playback session.
pub trait AudioOutputAdapter: Send + Sync {
    /// Human-readable adapter identifier for observability (`"teamspeak"`, `"browser"`, etc.).
    fn name(&self) -> &'static str;

    /// Returns `true` when this adapter is currently able to accept audio frames.
    fn is_available(&self) -> bool;

    /// Delivers a single Opus frame to this consumer adapter.
    /// Executed on this adapter's own isolated worker task; errors never abort sibling adapters.
    fn send_opus_frame<'a>(
        &'a self,
        frame: Arc<[u8]>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

struct AudioAdapterSlot {
    adapter: Arc<dyn AudioOutputAdapter>,
    tx: Mutex<Option<mpsc::Sender<Arc<[u8]>>>>,
    cancelled: Arc<AtomicBool>,
    dropped_frames: Arc<AtomicU64>,
}

impl AudioAdapterSlot {
    fn new(adapter: Arc<dyn AudioOutputAdapter>) -> Self {
        Self {
            adapter,
            tx: Mutex::new(None),
            cancelled: Arc::new(AtomicBool::new(false)),
            dropped_frames: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Lazily spawns this adapter's dedicated worker task when a Tokio runtime is available.
    fn ensure_sender(&self) -> Option<mpsc::Sender<Arc<[u8]>>> {
        if self.cancelled.load(Ordering::SeqCst) {
            return None;
        }
        let mut guard = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(ref sender) = *guard
            && !sender.is_closed()
        {
            return Some(sender.clone());
        }
        let handle = tokio::runtime::Handle::try_current().ok()?;
        let (tx, mut rx) = mpsc::channel::<Arc<[u8]>>(AUDIO_ADAPTER_QUEUE_CAPACITY);
        let adapter = Arc::clone(&self.adapter);
        let cancelled = Arc::clone(&self.cancelled);
        handle.spawn(async move {
            while let Some(frame) = rx.recv().await {
                if cancelled.load(Ordering::SeqCst) {
                    break;
                }
                if !adapter.is_available() {
                    continue;
                }
                if let Err(error) = adapter.send_opus_frame(frame).await {
                    tracing::debug!(
                        adapter = adapter.name(),
                        %error,
                        "audio output adapter worker failed to deliver frame; isolating failure"
                    );
                }
            }
        });
        *guard = Some(tx.clone());
        Some(tx)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut guard = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take();
    }
}

/// Selection of output destinations for a playback session.
#[derive(Clone, Copy, Debug, Default)]
pub enum AudioTargets<'a> {
    /// Send the shared session to every connected output.
    #[default]
    Connected,
    /// Restrict delivery to the named adapters once the caller authorizes the destination.
    Only(&'a [&'a str]),
}

impl AudioTargets<'_> {
    fn includes(self, adapter: &str) -> bool {
        match self {
            Self::Connected => true,
            Self::Only(names) => names.contains(&adapter),
        }
    }
}

/// Non-blocking, fault-isolated fan-out distributor delivering Opus frames to N independent
/// output adapters, each backed by its own bounded queue and worker task.
#[derive(Clone, Default)]
pub struct AudioDistributor {
    slots: Arc<RwLock<Vec<Arc<AudioAdapterSlot>>>>,
}

impl AudioDistributor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an independent audio output adapter (e.g. `TeamSpeak`, `Browser`, mobile app).
    pub fn register(&self, adapter: Arc<dyn AudioOutputAdapter>) {
        let slot = Arc::new(AudioAdapterSlot::new(adapter));
        let _ = slot.ensure_sender();
        self.slots
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(slot);
    }

    /// Unregisters and cancels an audio output adapter by name, stopping its worker cleanly.
    pub fn unregister(&self, name: &str) -> bool {
        let removed: Vec<Arc<AudioAdapterSlot>> = {
            let mut guard = self
                .slots
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut gone = Vec::new();
            guard.retain(|slot| {
                if slot.adapter.name() == name {
                    gone.push(Arc::clone(slot));
                    false
                } else {
                    true
                }
            });
            gone
        };
        for slot in &removed {
            slot.cancel();
        }
        !removed.is_empty()
    }

    /// Cancels all registered adapter workers cleanly.
    pub fn shutdown(&self) {
        let all: Vec<Arc<AudioAdapterSlot>> = {
            let mut guard = self
                .slots
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for slot in all {
            slot.cancel();
        }
    }

    /// Returns the names of currently available adapters (useful for diagnostics and tests).
    #[must_use]
    pub fn available_adapters(&self) -> Vec<&'static str> {
        self.slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|slot| slot.adapter.is_available())
            .map(|slot| slot.adapter.name())
            .collect()
    }

    /// Returns the total frames dropped due to backpressure for the named adapter.
    #[must_use]
    pub fn dropped_frames(&self, name: &str) -> u64 {
        self.slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|slot| slot.adapter.name() == name)
            .map_or(0, |slot| slot.dropped_frames.load(Ordering::Relaxed))
    }

    /// Enqueues a single Opus frame to every available adapter without blocking.
    /// Slow consumers drop frames on their own bounded queue; fast consumers and the
    /// playback clock are never stalled.
    pub fn dispatch_opus_frame(&self, frame: &Arc<[u8]>) -> usize {
        self.dispatch_to(AudioTargets::Connected, frame)
    }

    /// Routes the original encoded frame without opening another media pipeline.
    pub fn dispatch_to(&self, targets: AudioTargets<'_>, frame: &Arc<[u8]>) -> usize {
        let snapshot: Vec<Arc<AudioAdapterSlot>> = self
            .slots
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        let mut enqueued = 0usize;
        for slot in snapshot {
            if !targets.includes(slot.adapter.name()) || !slot.adapter.is_available() {
                continue;
            }
            let Some(tx) = slot.ensure_sender() else {
                continue;
            };
            match tx.try_send(Arc::clone(frame)) {
                Ok(()) => enqueued += 1,
                Err(TrySendError::Full(_)) => {
                    let dropped = slot.dropped_frames.fetch_add(1, Ordering::Relaxed) + 1;
                    if dropped == 1 || dropped.is_multiple_of(50) {
                        tracing::debug!(
                            adapter = slot.adapter.name(),
                            dropped,
                            "audio output adapter queue full; dropping frame to preserve backpressure isolation"
                        );
                    }
                }
                Err(TrySendError::Closed(_)) => {}
            }
        }
        enqueued
    }
}

/// Browser `NowPlaying` output adapter implementing [`AudioOutputAdapter`].
/// Zero-allocation fast-path when zero browser listeners are connected; never blocks.
pub struct BrowserAudioAdapter {
    now_playing: NowPlayingService,
}

impl BrowserAudioAdapter {
    #[must_use]
    pub const fn new(now_playing: NowPlayingService) -> Self {
        Self { now_playing }
    }
}

impl AudioOutputAdapter for BrowserAudioAdapter {
    fn name(&self) -> &'static str {
        "browser"
    }

    fn is_available(&self) -> bool {
        self.now_playing.audio_listener_count() > 0
    }

    fn send_opus_frame<'a>(
        &'a self,
        frame: Arc<[u8]>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        self.now_playing.publish_opus_frame(&frame);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Platform-agnostic metadata describing an active live video broadcast session.
#[derive(Clone)]
pub struct VideoSessionInfo {
    pub session_id: String,
    pub title: String,
    pub target: MediaTarget,
    pub publisher: Arc<WebRtcPublisher>,
    pub media_stream: Arc<LiveWebmStream>,
}

/// Generic output adapter contract for video consumers (`Web`, `TeamSpeak`, `Discord`, etc.).
/// Registering a new adapter requires zero changes to `VideoPlayerService`.
pub trait VideoOutputAdapter: Send + Sync {
    /// Human-readable adapter identifier (`"web"`, `"teamspeak"`, `"discord"`).
    fn name(&self) -> &'static str;

    /// Logical media target owned by this video adapter.
    fn target(&self) -> MediaTarget;

    /// Called when a platform-agnostic video session targeting this adapter becomes live
    /// (or when this adapter reconnects mid-session). Must be non-blocking and fault-isolated.
    fn on_session_started(&self, session: VideoSessionInfo);

    /// Called when the video session identified by `session_id` ends or is replaced.
    fn on_session_ended<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

/// Browser `Web` video output adapter implementing [`VideoOutputAdapter`] symmetrically
/// alongside `TeamSpeak` and `Discord` adapters.
#[derive(Clone, Default)]
pub struct BrowserVideoAdapter {
    active_session: Arc<RwLock<Option<VideoSessionInfo>>>,
}

impl BrowserVideoAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn active_session(&self) -> Option<VideoSessionInfo> {
        self.active_session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl VideoOutputAdapter for BrowserVideoAdapter {
    fn name(&self) -> &'static str {
        "web"
    }

    fn target(&self) -> MediaTarget {
        MediaTarget::Web
    }

    fn on_session_started(&self, session: VideoSessionInfo) {
        *self
            .active_session
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session);
    }

    fn on_session_ended<'a>(
        &'a self,
        session_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let mut guard = self
                .active_session
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard
                .as_ref()
                .is_some_and(|active| active.session_id == session_id)
            {
                *guard = None;
            }
        })
    }
}

/// Platform-agnostic video adapter factory and session distributor supporting N independent
/// [`VideoOutputAdapter`]s selected by [`MediaTarget`] with mid-session reconnect support.
#[derive(Clone, Default)]
pub struct VideoDistributor {
    adapters: Arc<RwLock<Vec<Arc<dyn VideoOutputAdapter>>>>,
    current_session: Arc<RwLock<Option<VideoSessionInfo>>>,
}

impl VideoDistributor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a video output adapter in the shared factory/registry.
    /// If a video session targeting this adapter is already active, attaches it mid-session.
    pub fn register(&self, adapter: Arc<dyn VideoOutputAdapter>) {
        let active = {
            let mut guard = self
                .adapters
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let active = self
                .current_session
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            guard.push(Arc::clone(&adapter));
            active
        };
        if let Some(session) = active
            && session.target == adapter.target()
        {
            adapter.on_session_started(session);
        }
        drop(adapter);
    }

    /// Selects the registered [`VideoOutputAdapter`] for `target` through the unified factory.
    #[must_use]
    pub fn select_adapter(&self, target: MediaTarget) -> Option<Arc<dyn VideoOutputAdapter>> {
        self.adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|adapter| adapter.target() == target)
            .cloned()
    }

    /// Lists all targets currently backed by a registered video adapter.
    #[must_use]
    pub fn registered_targets(&self) -> Vec<MediaTarget> {
        self.adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|adapter| adapter.target())
            .collect()
    }

    /// Returns the currently active video session, if any.
    #[must_use]
    pub fn current_session(&self) -> Option<VideoSessionInfo> {
        self.current_session
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Publishes a newly started video session to the adapter(s) matching `session.target`.
    pub fn notify_session_started(&self, session: VideoSessionInfo) {
        let matching: Vec<Arc<dyn VideoOutputAdapter>> = {
            let mut guard = self
                .current_session
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = Some(session.clone());
            drop(guard);
            self.adapters
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|adapter| adapter.target() == session.target)
                .cloned()
                .collect()
        };
        for adapter in matching {
            adapter.on_session_started(session.clone());
        }
        drop(session);
    }

    /// Notifies all registered adapters that `session_id` has ended.
    /// Clears `current_session` only if it still matches `session_id` (preventing stale races).
    pub async fn notify_session_ended(&self, session_id: &str) {
        {
            let mut guard = self
                .current_session
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard
                .as_ref()
                .is_some_and(|active| active.session_id == session_id)
            {
                *guard = None;
            }
        }
        let snapshot: Vec<Arc<dyn VideoOutputAdapter>> = self
            .adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for adapter in snapshot {
            adapter.on_session_ended(session_id).await;
        }
    }

    /// Re-attaches a specific adapter (e.g. `"teamspeak"` after reconnecting) to an
    /// already-active video session matching its target without restarting the pipeline.
    pub fn reattach_adapter(&self, adapter_name: &str) -> bool {
        let Some(session) = self.current_session() else {
            return false;
        };
        let matching: Vec<Arc<dyn VideoOutputAdapter>> = self
            .adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|a| a.name() == adapter_name && a.target() == session.target)
            .cloned()
            .collect();
        if matching.is_empty() {
            return false;
        }
        for adapter in matching {
            adapter.on_session_started(session.clone());
        }
        true
    }
}
