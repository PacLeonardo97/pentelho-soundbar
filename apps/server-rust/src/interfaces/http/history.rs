use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::app::AppState;
use crate::domain::history::{
    HistoryCategory, HistoryEntry, HistoryFilter, HistoryStatus, MediaTarget,
};
use crate::infrastructure::repositories::history::HistoryRepository;
use crate::shared::error::AppResult;
use crate::shared::pagination::{PaginatedResponse, Pagination};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/history", get(list_history))
}

#[utoipa::path(
    get,
    path = "/api/history",
    params(
        ("page" = Option<u64>, Query, description = "Page number"),
        ("limit" = Option<u64>, Query, description = "Items per page (1-100)"),
        ("category" = Option<String>, Query, description = "Optional history category filter (sound, music, video, voice, tts, bot)"),
        ("kind" = Option<String>, Query, description = "Alias for category"),
        ("action" = Option<String>, Query, description = "Optional action filter (e.g. music.play)"),
        ("provider" = Option<String>, Query, description = "Optional provider filter"),
        ("status" = Option<String>, Query, description = "Optional status filter"),
        ("requestedBy" = Option<String>, Query, description = "Optional requester filter"),
        ("target" = Option<String>, Query, description = "Optional playback target filter (all, teamspeak, discord, web)"),
        ("correlationId" = Option<String>, Query, description = "Optional correlation UUID filter"),
        ("from" = Option<String>, Query, description = "Optional ISO-8601 UTC lower bound"),
        ("to" = Option<String>, Query, description = "Optional ISO-8601 UTC upper bound")
    ),
    responses((status = 200, body = PaginatedResponse<HistoryEntry>))
)]
#[allow(clippy::implicit_hasher)]
pub async fn list_history(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> AppResult<Json<PaginatedResponse<HistoryEntry>>> {
    let raw_category = query.get("category").or_else(|| query.get("kind"));
    let category = match raw_category.map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() => Some(raw.parse::<HistoryCategory>()?),
        _ => None,
    };
    let status = match query.get("status").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() => Some(raw.parse::<HistoryStatus>()?),
        _ => None,
    };
    let target_adapter = match query.get("target").map(String::as_str) {
        Some(raw) if !raw.trim().is_empty() && !raw.trim().eq_ignore_ascii_case("all") => {
            Some(raw.parse::<MediaTarget>()?)
        }
        _ => None,
    };

    let filter = HistoryFilter {
        category,
        action: query
            .get("action")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        provider: query
            .get("provider")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        status,
        requested_by: query
            .get("requestedBy")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        target_adapter,
        correlation_id: query
            .get("correlationId")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        from: query.get("from").cloned().filter(|s| !s.trim().is_empty()),
        to: query.get("to").cloned().filter(|s| !s.trim().is_empty()),
    };

    let pagination = Pagination::from_query(&query)?;
    let repo = HistoryRepository::new(state.db.clone());
    let page = tokio::task::spawn_blocking(move || repo.paginate(pagination, &filter))
        .await
        .map_err(|err| {
            crate::shared::error::AppError::internal(format!("Falha ao consultar histórico: {err}"))
        })??;
    Ok(Json(page))
}
