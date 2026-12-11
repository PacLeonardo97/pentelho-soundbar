use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Lifecycle state of an isolated native FFI worker subprocess (e.g. Whisper/ONNX/Piper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkerLifecycleState {
    Stopped,
    Starting,
    Ready,
    Busy,
    Restarting,
    CircuitOpen,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerSupervisorPolicy {
    pub max_restarts_in_window: usize,
    pub restart_window: Duration,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    pub circuit_cooldown: Duration,
}

impl Default for WorkerSupervisorPolicy {
    fn default() -> Self {
        Self {
            max_restarts_in_window: 3,
            restart_window: Duration::from_secs(60),
            backoff_base: Duration::from_millis(500),
            backoff_max: Duration::from_secs(15),
            circuit_cooldown: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkerHealthSnapshot {
    pub worker_name: String,
    pub state: WorkerLifecycleState,
    pub consecutive_crashes: u32,
    pub total_restarts: u64,
    pub last_exit_code: Option<i32>,
    pub last_signal_name: Option<String>,
    pub last_error: Option<String>,
}

/// Classifies POSIX signal exit codes (`128 + signal`) for crash diagnostics.
#[must_use]
pub fn classify_exit_signal(exit_code: i32) -> Option<&'static str> {
    match exit_code {
        132 => Some("SIGILL (illegal CPU instruction)"),
        134 => Some("SIGABRT (native abort/assertion)"),
        135 => Some("SIGBUS (bus error)"),
        137 => Some("SIGKILL (killed / possible OOM)"),
        139 => Some("SIGSEGV (segmentation fault)"),
        143 => Some("SIGTERM (terminated)"),
        _ => None,
    }
}

/// Pure-domain supervisor state machine with exponential backoff and circuit breaker
/// for isolating native FFI crashes (SIGILL/SIGSEGV/SIGABRT/OOM) from the main backend.
#[derive(Debug)]
pub struct WorkerSupervisor {
    worker_name: String,
    policy: WorkerSupervisorPolicy,
    state: WorkerLifecycleState,
    crash_timestamps: VecDeque<Instant>,
    consecutive_crashes: u32,
    total_restarts: u64,
    last_exit_code: Option<i32>,
    last_signal_name: Option<String>,
    last_error: Option<String>,
    circuit_open_until: Option<Instant>,
}

impl WorkerSupervisor {
    #[must_use]
    pub fn new(worker_name: impl Into<String>, policy: WorkerSupervisorPolicy) -> Self {
        Self {
            worker_name: worker_name.into(),
            policy,
            state: WorkerLifecycleState::Stopped,
            crash_timestamps: VecDeque::new(),
            consecutive_crashes: 0,
            total_restarts: 0,
            last_exit_code: None,
            last_signal_name: None,
            last_error: None,
            circuit_open_until: None,
        }
    }

    pub fn mark_ready(&mut self) {
        self.state = WorkerLifecycleState::Ready;
        self.consecutive_crashes = 0;
        self.circuit_open_until = None;
        self.last_error = None;
    }

    /// Returns whether the supervisor allows launching/dispatching work at `now`.
    pub fn can_accept_work(&mut self, now: Instant) -> bool {
        if self.state == WorkerLifecycleState::CircuitOpen {
            if self.circuit_open_until.is_some_and(|until| now >= until) {
                self.state = WorkerLifecycleState::Starting;
                self.circuit_open_until = None;
                self.crash_timestamps.clear();
                return true;
            }
            return false;
        }
        !matches!(self.state, WorkerLifecycleState::Failed)
    }

    /// Records a worker crash / unexpected exit and returns the backoff delay before restart,
    /// or `None` if the circuit breaker tripped (`WorkerLifecycleState::CircuitOpen`).
    pub fn record_crash(
        &mut self,
        exit_code: Option<i32>,
        error: impl Into<String>,
        now: Instant,
    ) -> Option<Duration> {
        self.last_exit_code = exit_code;
        self.last_signal_name = exit_code.and_then(classify_exit_signal).map(str::to_owned);
        self.last_error = Some(error.into());
        self.consecutive_crashes = self.consecutive_crashes.saturating_add(1);
        self.total_restarts = self.total_restarts.saturating_add(1);

        let cutoff = now.checked_sub(self.policy.restart_window);
        while let Some(&front) = self.crash_timestamps.front() {
            if cutoff.is_some_and(|c| front < c) {
                self.crash_timestamps.pop_front();
            } else {
                break;
            }
        }
        self.crash_timestamps.push_back(now);

        if self.crash_timestamps.len() >= self.policy.max_restarts_in_window {
            self.state = WorkerLifecycleState::CircuitOpen;
            self.circuit_open_until = Some(now + self.policy.circuit_cooldown);
            return None;
        }

        self.state = WorkerLifecycleState::Restarting;
        let shift = self.consecutive_crashes.saturating_sub(1).min(8);
        let factor = 1u32.checked_shl(shift).unwrap_or(256);
        let delay = self
            .policy
            .backoff_base
            .saturating_mul(factor)
            .min(self.policy.backoff_max);
        Some(delay)
    }

    #[must_use]
    pub fn snapshot(&self) -> WorkerHealthSnapshot {
        WorkerHealthSnapshot {
            worker_name: self.worker_name.clone(),
            state: self.state,
            consecutive_crashes: self.consecutive_crashes,
            total_restarts: self.total_restarts,
            last_exit_code: self.last_exit_code,
            last_signal_name: self.last_signal_name.clone(),
            last_error: self.last_error.clone(),
        }
    }
}
