//! 20-second interactive confirmation manager for mutating Docker container controls.
//! Guarantees requester-only interaction, strict TTL expiration, and atomic single execution.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::host_agent::contracts::ContainerAction;

pub const CONFIRMATION_TTL: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct PendingConfirmation {
    pub request_id: String,
    pub action: ContainerAction,
    pub container: String,
    pub requester_user_id: u64,
    pub guild_id: u64,
    pub expires_at: Instant,
    pub consumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationDecision {
    Accepted {
        request_id: String,
        action: ContainerAction,
        container: String,
        guild_id: u64,
    },
    Declined {
        action: ContainerAction,
        container: String,
    },
    WrongUser,
    Expired,
    AlreadyConsumed,
    NotFound,
}

#[derive(Clone, Default)]
pub struct ConfirmationManager {
    pending: Arc<Mutex<HashMap<String, PendingConfirmation>>>,
}

impl ConfirmationManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create(
        &self,
        action: ContainerAction,
        container: String,
        requester_user_id: u64,
        guild_id: u64,
    ) -> PendingConfirmation {
        self.create_with_ttl(
            action,
            container,
            requester_user_id,
            guild_id,
            CONFIRMATION_TTL,
        )
    }

    pub fn create_with_ttl(
        &self,
        action: ContainerAction,
        container: String,
        requester_user_id: u64,
        guild_id: u64,
        ttl: Duration,
    ) -> PendingConfirmation {
        let now = Instant::now();
        let entry = PendingConfirmation {
            request_id: Uuid::new_v4().to_string(),
            action,
            container,
            requester_user_id,
            guild_id,
            expires_at: now + ttl,
            consumed: false,
        };
        let mut guard = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.retain(|_, item| item.expires_at > now && !item.consumed);
        guard.insert(entry.request_id.clone(), entry.clone());
        entry
    }

    /// Atomically evaluates and consumes a confirmation decision.
    pub fn decide(
        &self,
        request_id: &str,
        clicker_user_id: u64,
        accept: bool,
    ) -> ConfirmationDecision {
        let now = Instant::now();
        let mut guard = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = guard.get_mut(request_id) else {
            return ConfirmationDecision::NotFound;
        };
        if entry.requester_user_id != clicker_user_id {
            return ConfirmationDecision::WrongUser;
        }
        if entry.consumed {
            return ConfirmationDecision::AlreadyConsumed;
        }
        if now >= entry.expires_at {
            entry.consumed = true;
            return ConfirmationDecision::Expired;
        }
        entry.consumed = true;
        if accept {
            ConfirmationDecision::Accepted {
                request_id: entry.request_id.clone(),
                action: entry.action,
                container: entry.container.clone(),
                guild_id: entry.guild_id,
            }
        } else {
            ConfirmationDecision::Declined {
                action: entry.action,
                container: entry.container.clone(),
            }
        }
    }

    /// Marks an entry as expired/consumed if it was not already decided (used by the 20s timeout task).
    /// Returns `true` if this call transitioned the entry to expired (so the caller should edit the message).
    pub fn expire_if_pending(&self, request_id: &str) -> bool {
        let mut guard = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(entry) = guard.get_mut(request_id) else {
            return false;
        };
        if entry.consumed {
            return false;
        }
        entry.consumed = true;
        true
    }
}

/// Parses a Discord button `custom_id` of the form `docker:<requestId>:accept` or `docker:<requestId>:decline`.
#[must_use]
pub fn parse_docker_button_id(custom_id: &str) -> Option<(&str, bool)> {
    let rest = custom_id.strip_prefix("docker:")?;
    let (request_id, verb) = rest.rsplit_once(':')?;
    if request_id.is_empty() {
        return None;
    }
    match verb {
        "accept" => Some((request_id, true)),
        "decline" => Some((request_id, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_requester_ownership_and_single_execution() {
        let mgr = ConfirmationManager::new();
        let pending = mgr.create(ContainerAction::Restart, "n8n".to_owned(), 100, 200);

        // Third-party click is rejected without consuming the pending confirmation.
        assert_eq!(
            mgr.decide(&pending.request_id, 999, true),
            ConfirmationDecision::WrongUser
        );

        // Requester accepts once.
        assert_eq!(
            mgr.decide(&pending.request_id, 100, true),
            ConfirmationDecision::Accepted {
                request_id: pending.request_id.clone(),
                action: ContainerAction::Restart,
                container: "n8n".to_owned(),
                guild_id: 200,
            }
        );

        // Repeated click is rejected (single execution guarantee).
        assert_eq!(
            mgr.decide(&pending.request_id, 100, true),
            ConfirmationDecision::AlreadyConsumed
        );
    }

    #[test]
    fn expires_after_ttl() {
        let mgr = ConfirmationManager::new();
        let pending = mgr.create_with_ttl(
            ContainerAction::Stop,
            "minecraft-server".to_owned(),
            100,
            200,
            Duration::from_millis(1),
        );
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(
            mgr.decide(&pending.request_id, 100, true),
            ConfirmationDecision::Expired
        );
    }
}
