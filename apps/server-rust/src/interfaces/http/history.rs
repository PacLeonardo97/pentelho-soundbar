use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::Value;

use crate::app::AppState;
use crate::infrastructure::repositories::history::HistoryRepository;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::{PaginatedResponse, Pagination};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/history", get(list_history))
}

fn validate_kind(kind: &str) -> AppResult<()> {
    let mut bytes = kind.bytes();
    let Some(first) = bytes.next() else {
        return Err(AppError::bad_request("Filtro kind inválido"));
    };
    if !first.is_ascii_lowercase()
        || kind.len() > 50
        || !bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(AppError::bad_request("Filtro kind inválido"));
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/history",
    params(
        ("page" = Option<u64>, Query, description = "Page number"),
        ("limit" = Option<u64>, Query, description = "Items per page (1-100)"),
        ("kind" = Option<String>, Query, description = "Optional history category filter")
    ),
    responses((status = 200, body = PaginatedResponse<Value>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_history(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<Value>>> {
    let kind = query.get("kind").map(String::as_str);
    if let Some(k) = kind {
        validate_kind(k)?;
    }
    let pagination = Pagination::from_query(&query)?;
    let repo = HistoryRepository::new(state.db.clone());
    Ok(Json(repo.paginate(pagination, kind)?))
}
