use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use serde::Serialize;
use utoipa::ToSchema;

use crate::app::AppState;
use crate::domain::audio::playback::PlaybackStatus;
use crate::domain::auto_channel::AutoChannelStatusSnapshot;
use crate::domain::history::{HistoryEntry, HistoryFilter};
use crate::domain::video::player::VideoPlaybackStatus;
use crate::infrastructure::repositories::history::HistoryRepository;
use crate::infrastructure::teamspeak::client::BotStatus;
use crate::shared::error::{AppError, AppResult};
use crate::shared::pagination::Pagination;

const OVERVIEW_RECENT_HISTORY_LIMIT: u64 = 8;

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverviewCounts {
    pub sounds: u64,
    pub commands: u64,
    pub users: usize,
    pub channels: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OverviewResponse {
    pub bot: BotStatus,
    pub counts: OverviewCounts,
    pub auto_channel: AutoChannelStatusSnapshot,
    pub playback: PlaybackStatus,
    pub video: VideoPlaybackStatus,
    pub recent_history: Vec<HistoryEntry>,
    pub generated_at: String,
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/overview", get(get_overview))
}

#[utoipa::path(
    get,
    path = "/api/overview",
    responses(
        (status = 200, body = OverviewResponse, description = "Aggregated overview snapshot for the Dashboard page")
    )
)]
pub async fn get_overview(State(state): State<AppState>) -> AppResult<Json<OverviewResponse>> {
    let db_counts = state.db.clone();
    let db_history = state.db.clone();
    let ((sounds_count, commands_count), recent_page) = tokio::task::spawn_blocking(move || {
        let counts = db_counts.with_read_conn(|conn| {
            conn.query_row(
                "SELECT (SELECT COUNT(*) FROM sounds), (SELECT COUNT(*) FROM commands)",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
        })?;
        let history_repo = HistoryRepository::new(db_history);
        let recent = history_repo.paginate(
            Pagination {
                page: 1,
                limit: OVERVIEW_RECENT_HISTORY_LIMIT,
                offset: 0,
            },
            &HistoryFilter::default(),
        )?;
        Ok::<_, AppError>((counts, recent))
    })
    .await
    .map_err(|err| AppError::internal(format!("Falha ao montar visão geral: {err}")))??;

    let ts_status = state.teamspeak.status();
    let users_count = state.teamspeak.users().len();
    let channels_count = state.teamspeak.channels().len();
    let ac_cfg = state.settings.auto_channel();
    let own_uid = state.teamspeak.own_uid();
    let auto_channel = state.auto_channel.status_with_client_id(
        &ac_cfg,
        ts_status.connected,
        ts_status.channel_id.clone(),
        own_uid.as_deref(),
        state.teamspeak.client_id(),
    );

    let playback = state.playback.status();
    let video = state.video_player.status();

    Ok(Json(OverviewResponse {
        bot: ts_status,
        counts: OverviewCounts {
            sounds: u64::try_from(sounds_count).unwrap_or(0),
            commands: u64::try_from(commands_count).unwrap_or(0),
            users: users_count,
            channels: channels_count,
        },
        auto_channel,
        playback,
        video,
        recent_history: recent_page.data,
        generated_at: Utc::now().to_rfc3339(),
    }))
}
