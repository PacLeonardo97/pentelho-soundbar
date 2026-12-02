use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app::AppState;
use crate::shared::error::AppResult;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthUserResponse {
    pub id: i64,
    pub username: String,
    pub role: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OkResponse {
    pub ok: bool,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
}

#[utoipa::path(
    post,
    path = "/api/auth/login",
    request_body = LoginRequest,
    responses(
        (status = 200, body = AuthUserResponse),
        (status = 401, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(payload): Json<LoginRequest>,
) -> AppResult<(CookieJar, Json<AuthUserResponse>)> {
    let (sid, session) = state.auth.login(&payload.username, &payload.password)?;
    let cookie = Cookie::build(("sid", sid))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.auth.cookie_secure())
        .build();

    Ok((
        jar.add(cookie),
        Json(AuthUserResponse {
            id: session.id,
            username: session.username,
            role: session.role,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/auth/logout",
    responses((status = 200, body = OkResponse))
)]
pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<(CookieJar, Json<OkResponse>)> {
    if let Some(cookie) = jar.get("sid") {
        state.auth.logout(cookie.value());
    }
    let removal = Cookie::build(("sid", "")).path("/").build();
    Ok((jar.remove(removal), Json(OkResponse { ok: true })))
}

#[utoipa::path(
    get,
    path = "/api/auth/me",
    responses(
        (status = 200, body = AuthUserResponse),
        (status = 401, body = crate::shared::error::ErrorBody)
    )
)]
pub async fn me(
    State(state): State<AppState>,
    jar: CookieJar,
) -> AppResult<Json<AuthUserResponse>> {
    let sid = jar.get("sid").map(Cookie::value);
    let session = state.auth.authenticate_cookie(sid)?;
    Ok(Json(AuthUserResponse {
        id: session.id,
        username: session.username,
        role: session.role,
    }))
}
