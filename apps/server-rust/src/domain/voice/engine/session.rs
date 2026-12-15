use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::contracts::{ActivationPolicy, AudioFrame, AudioSource};

/// Explicit Voice Session state machine (Stage 5.1 of `REFACTOR.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VoiceSessionState {
    Idle,
    WakeDetected,
    Acknowledging,
    ListeningCommand,
    Transcribing,
    Executing,
    Cooldown,
}

/// Explicit reason why a voice session terminated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionCloseReason {
    Completed,
    NoCommandMatched,
    Timeout,
    Cancelled,
    Disconnected,
    Error(String),
}

/// Serializable snapshot of a single active or recently-closed voice session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionSnapshot {
    pub session_id: Uuid,
    pub correlation_id: Uuid,
    pub source: AudioSource,
    pub state: VoiceSessionState,
    pub selected_stt_provider: String,
    pub executed_commands: u8,
    pub close_reason: Option<SessionCloseReason>,
}

#[derive(Debug, Clone)]
pub struct VoiceSession {
    pub session_id: Uuid,
    pub correlation_id: Uuid,
    pub source: AudioSource,
    pub state: VoiceSessionState,
    pub created_at: Instant,
    pub listening_opened_at: Option<Instant>,
    pub deadline: Option<Instant>,
    pub cooldown_until: Option<Instant>,
    pub selected_stt_provider: String,
    pub executed_commands: u8,
    pub response_emitted: bool,
    pub close_reason: Option<SessionCloseReason>,
}

impl VoiceSession {
    #[must_use]
    pub fn snapshot(&self) -> VoiceSessionSnapshot {
        VoiceSessionSnapshot {
            session_id: self.session_id,
            correlation_id: self.correlation_id,
            source: self.source.clone(),
            state: self.state,
            selected_stt_provider: self.selected_stt_provider.clone(),
            executed_commands: self.executed_commands,
            close_reason: self.close_reason.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTransitionError {
    TooManyConcurrentSessions {
        max: usize,
    },
    InCooldown,
    NoActiveSession,
    InvalidState {
        expected: VoiceSessionState,
        actual: VoiceSessionState,
    },
    StaleAudio,
    SessionExpired,
    SessionMismatch,
    DuplicateCommandExecution,
}

/// Deterministic, per-user/per-origin Voice Session orchestrator implementing:
/// `Idle -> WakeDetected -> Acknowledging -> ListeningCommand -> Transcribing -> Executing -> Cooldown -> Idle`.
#[derive(Debug)]
pub struct VoiceSessionOrchestrator {
    sessions: HashMap<String, VoiceSession>,
    max_concurrent_sessions: usize,
    command_window: Duration,
    cooldown_duration: Duration,
}

impl Default for VoiceSessionOrchestrator {
    fn default() -> Self {
        Self::new(4, Duration::from_secs(10), Duration::from_secs(2))
    }
}

impl VoiceSessionOrchestrator {
    #[must_use]
    pub fn new(
        max_concurrent_sessions: usize,
        command_window: Duration,
        cooldown_duration: Duration,
    ) -> Self {
        Self {
            sessions: HashMap::new(),
            max_concurrent_sessions: max_concurrent_sessions.max(1),
            command_window: command_window.max(Duration::from_secs(1)),
            cooldown_duration,
        }
    }

    pub fn set_command_window(&mut self, window: Duration) {
        self.command_window = window.max(Duration::from_secs(1));
    }
    pub fn set_max_concurrent_sessions(&mut self, max: usize) {
        self.max_concurrent_sessions = max.max(1);
    }

    /// Returns the earliest monotonic deadline among active `ListeningCommand` sessions,
    /// allowing any transport adapter to schedule a single non-polling wakeup without
    /// duplicating domain timeout rules.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.sessions
            .values()
            .filter(|s| s.state == VoiceSessionState::ListeningCommand)
            .filter_map(|s| s.deadline)
            .min()
    }

    /// Removes expired cooldowns and times out expired `ListeningCommand` sessions.
    pub fn sweep_expired(&mut self, now: Instant) -> Vec<VoiceSessionSnapshot> {
        let mut closed = Vec::new();
        let keys: Vec<String> = self.sessions.keys().cloned().collect();
        for key in keys {
            let remove = if let Some(s) = self.sessions.get_mut(&key) {
                match s.state {
                    VoiceSessionState::Cooldown => {
                        s.cooldown_until.is_some_and(|until| now >= until)
                    }
                    VoiceSessionState::ListeningCommand
                        if s.deadline.is_some_and(|dl| now >= dl) =>
                    {
                        s.state = VoiceSessionState::Idle;
                        s.deadline = None;
                        s.close_reason = Some(SessionCloseReason::Timeout);
                        if !s.response_emitted {
                            s.response_emitted = true;
                            closed.push(s.snapshot());
                        }
                        true
                    }
                    _ => false,
                }
            } else {
                false
            };
            if remove {
                self.sessions.remove(&key);
            }
        }
        closed
    }

    /// Starts a new session upon confirmed wake-word detection for `source`.
    /// - In `ActivationPolicy::Isolated` with `requires_ack == true`: enters `Acknowledging`.
    /// - In `ActivationPolicy::SinglePhrase` or `requires_ack == false`: enters `ListeningCommand`.
    pub fn on_wake_detected(
        &mut self,
        source: AudioSource,
        correlation_id: Uuid,
        stt_provider: String,
        policy: ActivationPolicy,
        requires_ack: bool,
        now: Instant,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        self.sweep_expired(now);
        let key = source.isolation_key();

        if let Some(existing) = self.sessions.get(&key) {
            if existing.state == VoiceSessionState::Cooldown
                && existing.cooldown_until.is_some_and(|until| now < until)
            {
                return Err(SessionTransitionError::InCooldown);
            }
        } else {
            let active_count = self
                .sessions
                .values()
                .filter(|s| s.state != VoiceSessionState::Cooldown)
                .count();
            if active_count >= self.max_concurrent_sessions {
                return Err(SessionTransitionError::TooManyConcurrentSessions {
                    max: self.max_concurrent_sessions,
                });
            }
        }

        let initial_state = match (policy, requires_ack) {
            (ActivationPolicy::Isolated, true) => VoiceSessionState::Acknowledging,
            _ => VoiceSessionState::ListeningCommand,
        };
        let (listening_opened_at, deadline) =
            if initial_state == VoiceSessionState::ListeningCommand {
                (Some(now), Some(now + self.command_window))
            } else {
                (None, None)
            };

        let session = VoiceSession {
            session_id: Uuid::new_v4(),
            correlation_id,
            source,
            state: initial_state,
            created_at: now,
            listening_opened_at,
            deadline,
            cooldown_until: None,
            selected_stt_provider: stt_provider,
            executed_commands: 0,
            response_emitted: false,
            close_reason: None,
        };
        let snap = session.snapshot();
        self.sessions.insert(key, session);
        Ok(snap)
    }

    /// Transitions `Acknowledging -> ListeningCommand` only AFTER the wake-word TTS prompt
    /// finishes playing, opening the command capture window at `now`.
    pub fn on_acknowledgement_finished(
        &mut self,
        source: &AudioSource,
        now: Instant,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let session_id = self
            .sessions
            .get(&source.isolation_key())
            .ok_or(SessionTransitionError::NoActiveSession)?
            .session_id;
        self.on_acknowledgement_finished_for_session(source, session_id, now)
    }

    /// Transitions a specific `session_id` from `Acknowledging -> ListeningCommand` only AFTER
    /// greeting playback completes, preventing stale playback callbacks from opening a window
    /// for a cancelled or newer session.
    pub fn on_acknowledgement_finished_for_session(
        &mut self,
        source: &AudioSource,
        session_id: Uuid,
        now: Instant,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let key = source.isolation_key();
        let session = self
            .sessions
            .get_mut(&key)
            .ok_or(SessionTransitionError::NoActiveSession)?;
        if session.session_id != session_id {
            return Err(SessionTransitionError::SessionMismatch);
        }
        if session.state != VoiceSessionState::Acknowledging {
            return Err(SessionTransitionError::InvalidState {
                expected: VoiceSessionState::Acknowledging,
                actual: session.state,
            });
        }
        session.state = VoiceSessionState::ListeningCommand;
        session.listening_opened_at = Some(now);
        session.deadline = Some(now + self.command_window);
        Ok(session.snapshot())
    }

    /// Cancels an `Acknowledging` session when greeting synthesis/playback fails or is cancelled,
    /// returning immediately to `Idle` without starting any command timeout timer.
    pub fn cancel_acknowledgement(
        &mut self,
        source: &AudioSource,
        session_id: Option<Uuid>,
        reason: SessionCloseReason,
    ) -> Option<VoiceSessionSnapshot> {
        let key = source.isolation_key();
        let should_cancel = self.sessions.get(&key).is_some_and(|s| {
            matches!(
                s.state,
                VoiceSessionState::Acknowledging | VoiceSessionState::WakeDetected
            ) && session_id.is_none_or(|id| s.session_id == id)
        });
        if !should_cancel {
            return None;
        }
        let mut session = self.sessions.remove(&key)?;
        session.state = VoiceSessionState::Idle;
        session.deadline = None;
        session.close_reason = Some(reason);
        Some(session.snapshot())
    }

    /// Validates that an incoming command audio frame belongs to an active `ListeningCommand`
    /// session for the exact same user/origin, is not expired, and was NOT captured before
    /// the listening window opened (stale audio rejection), transitioning to `Transcribing`
    /// and cancelling the listening timeout timer.
    pub fn begin_transcribing(
        &mut self,
        frame: &AudioFrame,
        now: Instant,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let key = frame.source.isolation_key();
        let session = self
            .sessions
            .get_mut(&key)
            .ok_or(SessionTransitionError::NoActiveSession)?;
        if session.state != VoiceSessionState::ListeningCommand {
            return Err(SessionTransitionError::InvalidState {
                expected: VoiceSessionState::ListeningCommand,
                actual: session.state,
            });
        }
        if session.deadline.is_some_and(|dl| now >= dl) {
            session.state = VoiceSessionState::Idle;
            session.deadline = None;
            session.response_emitted = true;
            session.close_reason = Some(SessionCloseReason::Timeout);
            self.sessions.remove(&key);
            return Err(SessionTransitionError::SessionExpired);
        }
        if let Some(opened_at) = session.listening_opened_at
            && frame.is_stale_for(opened_at)
        {
            return Err(SessionTransitionError::StaleAudio);
        }
        session.state = VoiceSessionState::Transcribing;
        session.deadline = None;
        Ok(session.snapshot())
    }

    /// Transitions `Transcribing -> Executing`, enforcing **at most 1 command per activation**.
    pub fn begin_executing(
        &mut self,
        source: &AudioSource,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let session_id = self
            .sessions
            .get(&source.isolation_key())
            .ok_or(SessionTransitionError::NoActiveSession)?
            .session_id;
        self.begin_executing_for_session(source, session_id)
    }

    /// Transitions a specific `session_id` from `Transcribing -> Executing`, rejecting stale
    /// STT results from closed/expired/replaced sessions and guaranteeing at most 1 response.
    pub fn begin_executing_for_session(
        &mut self,
        source: &AudioSource,
        session_id: Uuid,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let key = source.isolation_key();
        let session = self
            .sessions
            .get_mut(&key)
            .ok_or(SessionTransitionError::NoActiveSession)?;
        if session.session_id != session_id {
            return Err(SessionTransitionError::SessionMismatch);
        }
        if session.executed_commands >= 1 || session.response_emitted {
            return Err(SessionTransitionError::DuplicateCommandExecution);
        }
        if session.state != VoiceSessionState::Transcribing {
            return Err(SessionTransitionError::InvalidState {
                expected: VoiceSessionState::Transcribing,
                actual: session.state,
            });
        }
        session.executed_commands = 1;
        session.response_emitted = true;
        session.deadline = None;
        session.state = VoiceSessionState::Executing;
        Ok(session.snapshot())
    }

    /// Closes a session (entering `Cooldown` on normal completion, or clearing immediately on
    /// disconnect/cancel/error so no session is ever left stuck open).
    pub fn finish_session(
        &mut self,
        source: &AudioSource,
        reason: SessionCloseReason,
        now: Instant,
    ) -> Option<VoiceSessionSnapshot> {
        let session_id = self.sessions.get(&source.isolation_key())?.session_id;
        self.finish_session_for_id(source, session_id, reason, now)
            .ok()
    }

    /// Closes a specific `session_id`, rejecting late completions from already-closed or replaced
    /// sessions and guaranteeing that fallback responses cannot be emitted more than once.
    pub fn finish_session_for_id(
        &mut self,
        source: &AudioSource,
        session_id: Uuid,
        reason: SessionCloseReason,
        now: Instant,
    ) -> Result<VoiceSessionSnapshot, SessionTransitionError> {
        let key = source.isolation_key();
        let session = self
            .sessions
            .get_mut(&key)
            .ok_or(SessionTransitionError::NoActiveSession)?;
        if session.session_id != session_id {
            return Err(SessionTransitionError::SessionMismatch);
        }
        let enter_cooldown =
            matches!(reason, SessionCloseReason::Completed) && !self.cooldown_duration.is_zero();
        if matches!(
            reason,
            SessionCloseReason::Completed
                | SessionCloseReason::NoCommandMatched
                | SessionCloseReason::Timeout
        ) {
            session.response_emitted = true;
        }
        session.deadline = None;
        session.close_reason = Some(reason);
        if enter_cooldown {
            session.state = VoiceSessionState::Cooldown;
            session.cooldown_until = Some(now + self.cooldown_duration);
            Ok(session.snapshot())
        } else {
            session.state = VoiceSessionState::Idle;
            let snap = session.snapshot();
            self.sessions.remove(&key);
            Ok(snap)
        }
    }

    /// Immediately cancels and removes any active session for `source` without entering cooldown.
    pub fn cancel_session(
        &mut self,
        source: &AudioSource,
        reason: SessionCloseReason,
    ) -> Option<VoiceSessionSnapshot> {
        let key = source.isolation_key();
        let mut session = self.sessions.remove(&key)?;
        session.state = VoiceSessionState::Idle;
        session.deadline = None;
        session.close_reason = Some(reason);
        Some(session.snapshot())
    }

    /// Clears all `TeamSpeak` sessions on disconnect/reconnect while preserving browser/API sessions.
    pub fn clear_teamspeak_sessions(&mut self) -> Vec<VoiceSessionSnapshot> {
        let mut closed = Vec::new();
        self.sessions.retain(|_, session| {
            if matches!(session.source, AudioSource::TeamSpeak { .. }) {
                session.state = VoiceSessionState::Idle;
                session.close_reason = Some(SessionCloseReason::Disconnected);
                closed.push(session.snapshot());
                false
            } else {
                true
            }
        });
        closed
    }

    #[must_use]
    pub fn active_snapshots(&self) -> Vec<VoiceSessionSnapshot> {
        self.sessions.values().map(VoiceSession::snapshot).collect()
    }

    #[must_use]
    pub fn state_for(&self, source: &AudioSource) -> VoiceSessionState {
        self.sessions
            .get(&source.isolation_key())
            .map_or(VoiceSessionState::Idle, |s| s.state)
    }
}
