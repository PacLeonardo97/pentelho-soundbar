use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::cookie::CookieJar;

use crate::app::AppState;
use crate::shared::error::AppError;

const PUBLIC_API_PATHS: &[&str] = &["/api/health", "/api/ready", "/api/auth/login"];
const ADMIN_PATCH_PATHS: &[&str] = &["/api/settings", "/api/auto-channel/settings"];

pub async fn require_auth(
    State(state): State<AppState>,
    jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let path = request.uri().path();
    if !path.starts_with("/api/") || PUBLIC_API_PATHS.contains(&path) {
        return Ok(next.run(request).await);
    }

    let sid = jar
        .get("sid")
        .map(axum_extra::extract::cookie::Cookie::value);
    let session = state.auth.authenticate_cookie(sid)?;

    if (path.starts_with("/api/voice-triggers")
        || (request.method() == Method::PATCH && ADMIN_PATCH_PATHS.contains(&path)))
        && session.role != "admin"
    {
        return Err(AppError::forbidden("Permissão de administrador necessária"));
    }

    request.extensions_mut().insert(session);
    Ok(next.run(request).await)
}
