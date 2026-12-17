//! Platform-agnostic media distribution contracts and N-consumer audio fan-out.
//!
//! No output adapter (`TeamSpeak`, `Browser`, or future consumers) depends on any other
//! adapter. A single decoded/encoded media stream fans out to all registered adapters
//! with strict fault isolation: failure or disconnection of one adapter never interrupts
//! the playback session or other active consumers.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use crate::domain::now_playing::NowPlayingService;

/// Output adapter receiving 20 ms 48 kHz stereo Opus frames from the platform-agnostic
/// audio playback session.
pub trait AudioOutputAdapter: Send + Sync {
    /// Human-readable adapter identifier for observability (`"teamspeak"`, `"browser"`, etc.).
    fn name(&self) -> &'static str;

    /// Returns `true` when this adapter is currently able to accept audio frames.
    fn is_available(&self) -> bool;

    /// Delivers a single Opus frame to this consumer adapter.
    /// Errors are isolated to this adapter and never abort sibling adapters.
    fn send_opus_frame<'a>(
        &'a self,
        frame: Arc<[u8]>,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

/// Fault-isolated fan-out distributor delivering Opus frames to N independent output adapters.
#[derive(Clone, Default)]
pub struct AudioDistributor {
    adapters: Arc<RwLock<Vec<Arc<dyn AudioOutputAdapter>>>>,
}

impl AudioDistributor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an independent audio output adapter (e.g. `TeamSpeak`, `Browser`, mobile app).
    pub fn register(&self, adapter: Arc<dyn AudioOutputAdapter>) {
        self.adapters
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(adapter);
    }

    /// Returns the names of currently available adapters (useful for diagnostics and tests).
    #[must_use]
    pub fn available_adapters(&self) -> Vec<&'static str> {
        self.adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|a| a.is_available())
            .map(|a| a.name())
            .collect()
    }

    /// Fans out a single Opus frame to every available registered adapter.
    /// Returns the number of adapters that accepted the frame cleanly; adapter errors
    /// are logged and isolated so sibling consumers continue uninterrupted.
    pub async fn dispatch_opus_frame(&self, frame: Arc<[u8]>) -> usize {
        let snapshot: Vec<Arc<dyn AudioOutputAdapter>> = self
            .adapters
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        let mut delivered = 0usize;
        for adapter in snapshot {
            if !adapter.is_available() {
                continue;
            }
            match adapter.send_opus_frame(Arc::clone(&frame)).await {
                Ok(()) => delivered += 1,
                Err(error) => {
                    tracing::debug!(
                        adapter = adapter.name(),
                        %error,
                        "audio output adapter failed to deliver frame; isolating failure"
                    );
                }
            }
        }
        delivered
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
