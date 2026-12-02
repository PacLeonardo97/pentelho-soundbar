use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use scrypt::{Params, scrypt};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::config::env::Environment;
use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};

const SESSION_TTL_SECS: u64 = 12 * 60 * 60;

#[derive(Debug, Clone)]
pub struct Session {
    pub id: i64,
    pub username: String,
    pub role: String,
    pub expires_epoch_secs: u64,
}

#[derive(Clone)]
pub struct AuthService {
    db: Database,
    sessions: Arc<RwLock<HashMap<String, Session>>>,
    cookie_secure: bool,
}

impl AuthService {
    pub fn initialize(db: Database, env: &Environment) -> AppResult<Self> {
        if !env.admin_password.is_empty() {
            sync_admin_password(&db, &env.admin_username, &env.admin_password)?;
        }

        Ok(Self {
            db,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            cookie_secure: env.cookie_secure,
        })
    }

    pub fn cookie_secure(&self) -> bool {
        self.cookie_secure
    }

    pub fn login(&self, username: &str, password: &str) -> AppResult<(String, Session)> {
        let user: Option<(i64, String, String, String)> = self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, username, password_hash, role FROM users WHERE username = ?1",
            )?;
            let mut rows = stmt.query([username])?;
            if let Some(row) = rows.next()? {
                Ok(Some((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            } else {
                Ok(None)
            }
        })?;

        let Some((id, uname, stored_hash, role)) = user else {
            return Err(AppError::unauthorized("Credenciais inválidas"));
        };

        if !verify_scrypt_hash(password, &stored_hash) {
            return Err(AppError::unauthorized("Credenciais inválidas"));
        }

        let sid = Uuid::new_v4().to_string();
        let session = Session {
            id,
            username: uname,
            role,
            expires_epoch_secs: now_epoch_secs() + SESSION_TTL_SECS,
        };
        let mut guard = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(sid.clone(), session.clone());

        Ok((sid, session))
    }

    pub fn logout(&self, sid: &str) {
        let mut guard = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(sid);
    }

    pub fn authenticate_cookie(&self, sid: Option<&str>) -> AppResult<Session> {
        let Some(sid) = sid else {
            return Err(AppError::unauthorized("Não autenticado"));
        };
        let guard = self
            .sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(session) = guard.get(sid) else {
            return Err(AppError::unauthorized("Não autenticado"));
        };
        if session.expires_epoch_secs <= now_epoch_secs() {
            return Err(AppError::unauthorized("Não autenticado"));
        }
        Ok(session.clone())
    }
}

/// Node.js `crypto.scryptSync(password, salt, 64)` uses `N=16384 (log_n=14), r=8, p=1, dkLen=64`.
fn compute_node_scrypt(password: &str, salt: &str) -> [u8; 64] {
    let params = Params::new(14, 8, 1, 64).expect("valid static scrypt params");
    let mut output = [0u8; 64];
    scrypt(password.as_bytes(), salt.as_bytes(), &params, &mut output)
        .expect("scrypt derivation with valid params");
    output
}

pub fn hash_password(password: &str) -> String {
    let salt = Uuid::new_v4().to_string();
    let derived = compute_node_scrypt(password, &salt);
    format!("{salt}:{}", hex::encode(derived))
}

pub fn verify_scrypt_hash(password: &str, stored: &str) -> bool {
    let Some((salt, hex_hash)) = stored.split_once(':') else {
        return false;
    };
    if hex_hash.len() != 128 {
        return false;
    }
    let Ok(expected) = hex::decode(hex_hash) else {
        return false;
    };
    let derived = compute_node_scrypt(password, salt);
    bool::from(derived.as_slice().ct_eq(expected.as_slice()))
}

fn sync_admin_password(db: &Database, username: &str, password: &str) -> AppResult<()> {
    let existing: Option<(i64, String)> = db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT id, password_hash FROM users WHERE username = ?1")?;
        let mut rows = stmt.query([username])?;
        if let Some(row) = rows.next()? {
            Ok(Some((row.get(0)?, row.get(1)?)))
        } else {
            Ok(None)
        }
    })?;

    if let Some((id, current_hash)) = existing {
        if !verify_scrypt_hash(password, &current_hash) {
            let new_hash = hash_password(password);
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE users SET password_hash = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                    rusqlite::params![new_hash, id],
                )
            })?;
        }
    } else {
        let new_hash = hash_password(password);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO users(username, password_hash, role) VALUES (?1, ?2, 'admin')",
                rusqlite::params![username, new_hash],
            )
        })?;
    }

    Ok(())
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrypt_hash_roundtrip_and_rejection() {
        let hash = hash_password("s3cr3t-password");
        assert!(verify_scrypt_hash("s3cr3t-password", &hash));
        assert!(!verify_scrypt_hash("wrong-password", &hash));
        assert!(!verify_scrypt_hash("s3cr3t-password", "malformed"));
    }
}
