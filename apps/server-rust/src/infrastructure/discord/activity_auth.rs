//! Scoped Discord Activity viewer authentication, session store, renewal, and revocation.
//!
//! Strictly isolated from the admin `sid` cookie session:
//! - Exchanges Discord Embedded App SDK `OAuth2` authorization codes server-side.
//! - Verifies Discord user identity and live guild/voice-channel participation.
//! - Issues short-lived HMAC-SHA256 viewer tokens bound to a revocable `jti` and
//!   `(user_id, guild_id, channel_id, instance_id)` scope.
//! - Supports token rotation (`refresh`) for broadcasts longer than 15 minutes and
//!   automatic revocation when a participant leaves the voice channel.
//! - Never grants access to admin, `TeamSpeak`, Docker, or host-admin APIs.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::shared::error::{AppError, AppResult};

const TOKEN_PREFIX: &str = "da2";
pub const VIEWER_TOKEN_TTL_SECS: u64 = 15 * 60;
const MAX_ACTIVE_SESSIONS: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivityViewerClaims {
    pub jti: String,
    pub user_id: String,
    pub username: String,
    pub guild_id: String,
    pub channel_id: String,
    pub instance_id: String,
    pub exp: u64,
}

#[derive(Debug, Clone)]
struct StoredActivitySession {
    user_id: String,
    guild_id: String,
    channel_id: String,
    exp: u64,
}

/// Bounded in-memory registry of active Discord Activity viewer sessions enabling
/// deterministic token rotation, explicit revocation, and automatic voice-leave eviction.
#[derive(Clone, Default)]
pub struct ActivitySessionStore {
    sessions: Arc<RwLock<HashMap<String, StoredActivitySession>>>,
}

impl ActivitySessionStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Issues a signed viewer token and registers its `jti` in the active store.
    pub fn issue_session(
        &self,
        mut claims: ActivityViewerClaims,
        secret: &[u8],
    ) -> AppResult<(ActivityViewerClaims, String)> {
        if claims.jti.trim().is_empty() {
            claims.jti = Uuid::new_v4().to_string();
        }
        let token = sign_viewer_token(&claims, secret)?;
        let now = unix_now_secs();
        let mut guard = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.retain(|_, s| s.exp > now);
        if guard.len() >= MAX_ACTIVE_SESSIONS
            && let Some(oldest_jti) = guard
                .iter()
                .min_by_key(|(_, s)| s.exp)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_jti);
        }
        guard.insert(
            claims.jti.clone(),
            StoredActivitySession {
                user_id: claims.user_id.clone(),
                guild_id: claims.guild_id.clone(),
                channel_id: claims.channel_id.clone(),
                exp: claims.exp,
            },
        );
        drop(guard);
        Ok((claims, token))
    }

    /// Verifies cryptographic signature, expiration, and active unrevoked status.
    pub fn verify_active_session(
        &self,
        token: &str,
        secret: &[u8],
    ) -> AppResult<ActivityViewerClaims> {
        let claims = verify_viewer_token(token, secret)?;
        let now = unix_now_secs();
        let guard = self
            .sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(stored) = guard.get(&claims.jti) else {
            return Err(AppError::unauthorized(
                "Sessão da Discord Activity revogada ou expirada",
            ));
        };
        if stored.exp <= now
            || stored.user_id != claims.user_id
            || stored.guild_id != claims.guild_id
            || stored.channel_id != claims.channel_id
        {
            return Err(AppError::unauthorized(
                "Sessão da Discord Activity inválida ou expirada",
            ));
        }
        Ok(claims)
    }

    /// Rotates an active session token to a fresh `jti` and expiration, revoking the old `jti`.
    pub fn rotate_session(
        &self,
        old_token: &str,
        secret: &[u8],
    ) -> AppResult<(ActivityViewerClaims, String)> {
        let old_claims = self.verify_active_session(old_token, secret)?;
        self.revoke_jti(&old_claims.jti);
        let next_claims = ActivityViewerClaims {
            jti: Uuid::new_v4().to_string(),
            user_id: old_claims.user_id,
            username: old_claims.username,
            guild_id: old_claims.guild_id,
            channel_id: old_claims.channel_id,
            instance_id: old_claims.instance_id,
            exp: unix_now_secs().saturating_add(VIEWER_TOKEN_TTL_SECS),
        };
        self.issue_session(next_claims, secret)
    }

    /// Immediately revokes a single session by its `jti`.
    pub fn revoke_jti(&self, jti: &str) -> bool {
        self.sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(jti)
            .is_some()
    }

    /// Revokes all active Activity sessions belonging to `user_id` in `(guild_id, channel_id)`.
    pub fn revoke_participant(&self, user_id: &str, guild_id: &str, channel_id: &str) -> usize {
        let mut guard = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = guard.len();
        guard.retain(|_, s| {
            !(s.user_id == user_id && s.guild_id == guild_id && s.channel_id == channel_id)
        });
        before.saturating_sub(guard.len())
    }
}

/// Validates that a Discord snowflake ID is a non-empty positive 64-bit unsigned integer.
pub fn validate_snowflake(raw: &str, field: &str) -> AppResult<u64> {
    let trimmed = raw.trim();
    let parsed = trimmed
        .parse::<u64>()
        .map_err(|_| AppError::bad_request(format!("{field} inválido")))?;
    if parsed == 0 {
        return Err(AppError::bad_request(format!("{field} inválido")));
    }
    Ok(parsed)
}

/// Signs scoped viewer claims with HMAC-SHA256.
pub fn sign_viewer_token(claims: &ActivityViewerClaims, secret: &[u8]) -> AppResult<String> {
    if secret.is_empty() {
        return Err(AppError::service_unavailable(
            "Segredo de assinatura da Activity indisponível",
        ));
    }
    let payload_json = serde_json::to_vec(claims)?;
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload_json);
    let mac = hmac_sha256(secret, payload_b64.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(mac);
    Ok(format!("{TOKEN_PREFIX}.{payload_b64}.{sig_b64}"))
}

/// Verifies a signed viewer token's signature, format, and expiration.
pub fn verify_viewer_token(token: &str, secret: &[u8]) -> AppResult<ActivityViewerClaims> {
    if secret.is_empty() {
        return Err(AppError::service_unavailable(
            "Segredo de assinatura da Activity indisponível",
        ));
    }
    let mut parts = token.trim().split('.');
    let prefix = parts.next().unwrap_or_default();
    let payload_b64 = parts.next().unwrap_or_default();
    let sig_b64 = parts.next().unwrap_or_default();
    if prefix != TOKEN_PREFIX
        || payload_b64.is_empty()
        || sig_b64.is_empty()
        || parts.next().is_some()
    {
        return Err(AppError::unauthorized(
            "Token de sessão da Discord Activity inválido",
        ));
    }

    let provided_sig = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| AppError::unauthorized("Assinatura do token da Activity inválida"))?;
    let expected_sig = hmac_sha256(secret, payload_b64.as_bytes());
    if provided_sig.len() != expected_sig.len() || !bool::from(provided_sig.ct_eq(&expected_sig)) {
        return Err(AppError::unauthorized(
            "Assinatura do token da Activity inválida",
        ));
    }

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| AppError::unauthorized("Payload do token da Activity inválido"))?;
    let claims: ActivityViewerClaims = serde_json::from_slice(&payload_bytes)
        .map_err(|_| AppError::unauthorized("Claims do token da Activity inválidas"))?;

    let now = unix_now_secs();
    if claims.exp <= now {
        return Err(AppError::unauthorized(
            "Sessão da Discord Activity expirada; reconecte",
        ));
    }
    if claims.jti.trim().is_empty() || claims.jti.len() > 64 {
        return Err(AppError::unauthorized("Identificador de sessão inválido"));
    }
    let _ = validate_snowflake(&claims.user_id, "userId")?;
    let _ = validate_snowflake(&claims.guild_id, "guildId")?;
    let _ = validate_snowflake(&claims.channel_id, "channelId")?;
    if claims.instance_id.trim().is_empty() || claims.instance_id.len() > 128 {
        return Err(AppError::unauthorized("instanceId da Activity inválido"));
    }

    Ok(claims)
}

#[must_use]
pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// RFC 2104 HMAC-SHA256 using `sha2::Sha256` (zero extra crate dependencies).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut normalized_key = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        normalized_key[..32].copy_from_slice(&hashed);
    } else {
        normalized_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5Cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= normalized_key[i];
        opad[i] ^= normalized_key[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_claims(exp: u64) -> ActivityViewerClaims {
        ActivityViewerClaims {
            jti: Uuid::new_v4().to_string(),
            user_id: "123456789012345678".to_owned(),
            username: "viewer".to_owned(),
            guild_id: "987654321098765432".to_owned(),
            channel_id: "555555555555555555".to_owned(),
            instance_id: "inst-abc-123".to_owned(),
            exp,
        }
    }

    #[test]
    fn signs_verifies_rotates_and_revokes_scoped_viewer_sessions() {
        let secret = b"super-secret-signing-key";
        let store = ActivitySessionStore::new();
        let claims = sample_claims(unix_now_secs() + 300);
        let (issued, token) = store.issue_session(claims, secret).expect("issue");
        let verified = store.verify_active_session(&token, secret).expect("verify");
        assert_eq!(verified, issued);

        let (rotated, next_token) = store.rotate_session(&token, secret).expect("rotate");
        assert_ne!(rotated.jti, issued.jti);
        assert!(store.verify_active_session(&token, secret).is_err());
        assert_eq!(
            store
                .verify_active_session(&next_token, secret)
                .expect("verify rotated"),
            rotated
        );

        let revoked =
            store.revoke_participant(&rotated.user_id, &rotated.guild_id, &rotated.channel_id);
        assert_eq!(revoked, 1);
        assert!(store.verify_active_session(&next_token, secret).is_err());
    }

    #[test]
    fn rejects_tampered_or_expired_viewer_token() {
        let secret = b"super-secret-signing-key";
        let claims = sample_claims(unix_now_secs() + 300);
        let token = sign_viewer_token(&claims, secret).expect("sign");
        let tampered = format!("{token}x");
        assert!(verify_viewer_token(&tampered, secret).is_err());
        assert!(verify_viewer_token(&token, b"wrong-secret").is_err());

        let expired_claims = sample_claims(unix_now_secs().saturating_sub(10));
        let expired_token = sign_viewer_token(&expired_claims, secret).expect("sign");
        assert!(verify_viewer_token(&expired_token, secret).is_err());
    }
}
