use std::time::{Duration, Instant};

pub const FRAME_DURATION: Duration = Duration::from_millis(20);
pub const STALL_RESET_THRESHOLD: Duration = Duration::from_millis(100);

/// Paces 20 ms voice frames on a drift-free monotonic grid from the first available PCM frame.
#[derive(Debug, Default)]
pub struct AudioFrameClock {
    next_at: Option<Instant>,
}

impl AudioFrameClock {
    pub fn new() -> Self {
        Self { next_at: None }
    }

    pub async fn wait(&mut self) {
        let now = Instant::now();
        let due = self.next_at.unwrap_or(now);
        if due > now {
            tokio::time::sleep(due - now).await;
        }
        let after = Instant::now();
        self.next_at = if after.saturating_duration_since(due) >= STALL_RESET_THRESHOLD {
            Some(after + FRAME_DURATION)
        } else {
            Some(due + FRAME_DURATION)
        };
    }

    pub fn reset(&mut self) {
        self.next_at = None;
    }

    /// Deterministic step calculation for unit testing drift & stall reset without real sleeps.
    pub fn next_deadline(due_ms: u64, after_ms: u64) -> u64 {
        if after_ms.saturating_sub(due_ms) >= 100 {
            after_ms + 20
        } else {
            due_ms + 20
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_to_20ms_grid_and_resets_after_100ms_stall() {
        // Small jitter (3ms overshoot) stays anchored to ideal grid (due + 20).
        assert_eq!(AudioFrameClock::next_deadline(1000, 1003), 1020);
        // Genuine stall (>= 100ms) re-anchors to wall time (after + 20).
        assert_eq!(AudioFrameClock::next_deadline(1000, 1150), 1170);
    }
}
