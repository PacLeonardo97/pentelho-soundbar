use std::time::Instant;

use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::Response;
use axum_extra::extract::cookie::CookieJar;
use uuid::Uuid;

use crate::app::AppState;
use crate::shared::error::AppError;

const PUBLIC_API_PATHS: &[&str] = &["/api/health", "/api/ready", "/api/auth/login"];
const ADMIN_PATCH_PATHS: &[&str] = &["/api/settings", "/api/auto-channel/settings"];
const CORRELATION_HEADER: HeaderName = HeaderName::from_static("x-correlation-id");

/// Lightweight HTTP telemetry middleware: propagates or generates `X-Correlation-Id`
/// and records request counts, status classes, and latency in `DiagnosticsService`.
pub async fn track_http_telemetry(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().as_str().to_owned();
    let path = request.uri().path().to_owned();
    let correlation_id = request
        .headers()
        .get(&CORRELATION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .map_or_else(|| Uuid::new_v4().to_string(), ToOwned::to_owned);

    state.diagnostics.http_request_started();
    let started = Instant::now();
    let mut response = next.run(request).await;
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    let status_code = response.status().as_u16();

    state.diagnostics.http_request_finished(
        status_code,
        duration_ms,
        &method,
        &path,
        &correlation_id,
    );

    if let Ok(val) = HeaderValue::from_str(&correlation_id) {
        response.headers_mut().insert(CORRELATION_HEADER, val);
    }
    response
}

pub async fn require_auth(
    State(state): State<AppState>,
    jar: CookieJar,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let path = request.uri().path();
    if !path.starts_with("/api/")
        || PUBLIC_API_PATHS.contains(&path)
        || path.starts_with("/api/activity/")
    {
        return Ok(next.run(request).await);
    }

    let sid = jar
        .get("sid")
        .map(axum_extra::extract::cookie::Cookie::value);
    let session = state.auth.authenticate_cookie(sid)?;

    if (path.starts_with("/api/voice-triggers")
        || path.starts_with("/api/host-admin")
        || (request.method() == Method::PATCH && ADMIN_PATCH_PATHS.contains(&path)))
        && session.role != "admin"
    {
        return Err(AppError::forbidden("Permissão de administrador necessária"));
    }

    request.extensions_mut().insert(session);
    Ok(next.run(request).await)
}
