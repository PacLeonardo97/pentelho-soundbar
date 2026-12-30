use std::sync::Arc;

use axum::{Router, middleware as axum_mw};
use tokio::sync::broadcast;
use tower_http::trace::TraceLayer;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::config::env::Environment;
use crate::domain::audio::playback::PlaybackManager;
use crate::domain::auth::AuthService;
use crate::domain::auto_channel::AutoChannelManager;
use crate::domain::host_admin::{HostAdminService, config::HostAdminConfig};
use crate::domain::media::{
    AudioDistributor, BrowserAudioAdapter, BrowserVideoAdapter, VideoDistributor,
    VideoOutputAdapter,
};
use crate::domain::now_playing::NowPlayingService;
use crate::domain::prefetch::MediaPrefetchService;
use crate::domain::queue::QueueManager;
use crate::domain::torrent::engine::TorrentEngine;
use crate::domain::video::player::VideoPlayerService;
use crate::domain::voice::service::VoiceTriggerService;
use crate::infrastructure::db::Database;
use crate::infrastructure::diagnostics::DiagnosticsService;
use crate::infrastructure::discord::{DiscordAudioAdapter, DiscordManager, DiscordVideoAdapter};
use crate::infrastructure::repositories::settings::SettingsService;
use crate::infrastructure::teamspeak::audio_adapter::TeamSpeakAudioAdapter;
use crate::infrastructure::teamspeak::client::TeamSpeakManager;
use crate::infrastructure::teamspeak::video_adapter::TeamSpeakVideoAdapter;
use crate::interfaces::http::{
    activity, audio, auth, diagnostics, discord, events, health, history, host_admin, middleware,
    music, now_playing, overview, queue, settings, soundboard, teamspeak, video, voice_triggers,
};
use crate::interfaces::ws::{self, WsEnvelope, WsHub};
use crate::shared::error::AppResult;

const WS_CHANNEL_CAPACITY: usize = 512;

#[derive(Clone)]
pub struct AppState {
    pub failed_accelerators: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    pub capabilities: Arc<crate::infrastructure::hardware::capabilities::HardwareCapabilities>,
    pub env: Arc<Environment>,
    pub db: Database,
    pub auth: AuthService,
    pub settings: SettingsService,
    pub teamspeak: TeamSpeakManager,
    pub discord: DiscordManager,
    pub auto_channel: AutoChannelManager,
    pub queue: QueueManager,
    pub playback: PlaybackManager,
    pub media_audio: AudioDistributor,
    pub media_video: VideoDistributor,
    pub now_playing: NowPlayingService,
    pub video_player: VideoPlayerService,
    pub teamspeak_video: TeamSpeakVideoAdapter,
    pub discord_video: DiscordVideoAdapter,
    pub torrent: TorrentEngine,
    pub prefetch: MediaPrefetchService,
    pub voice: VoiceTriggerService,
    pub host_admin: HostAdminService,
    pub diagnostics: DiagnosticsService,
    pub ws_hub: WsHub,
    pub ws_tx: broadcast::Sender<WsEnvelope>,
}

impl AppState {
    pub fn new(env: Environment, db: Database) -> AppResult<Self> {
        let capabilities = Arc::new(
            crate::infrastructure::hardware::capabilities::HardwareCapabilities::load(&db)?
                .unwrap_or_default(),
        );
        Self::with_capabilities(env, db, capabilities)
    }

    pub fn with_capabilities(
        env: Environment,
        db: Database,
        capabilities: Arc<crate::infrastructure::hardware::capabilities::HardwareCapabilities>,
    ) -> AppResult<Self> {
        crate::infrastructure::tls::initialize_crypto_provider();
        env.storage.ensure_dirs()?;
        let auth = AuthService::initialize(db.clone(), &env)?;
        let settings = SettingsService::initialize(db.clone())?;
        let app_cfg = settings.application();
        let auto_channel = AutoChannelManager::new(&settings.auto_channel());
        let teamspeak = TeamSpeakManager::new();
        let discord = DiscordManager::new();
        let queue = QueueManager::new(db.clone());
        let playback = PlaybackManager::new(db.clone(), app_cfg.volume, app_cfg.music_volume);
        let now_playing = NowPlayingService::new();
        let media_audio = AudioDistributor::new();
        media_audio.register(Arc::new(TeamSpeakAudioAdapter::new(teamspeak.clone())));
        media_audio.register(Arc::new(BrowserAudioAdapter::new(now_playing.clone())));
        media_audio.register(Arc::new(DiscordAudioAdapter::new(discord.clone())));
        let video_player = VideoPlayerService::new(app_cfg.video_enabled, app_cfg.music_volume);
        video_player.load_persisted_volumes(&db);
        let torrent = TorrentEngine::new(db.clone());
        let _ = torrent.restore_dht_nodes();
        let prefetch = MediaPrefetchService::new();
        let voice = VoiceTriggerService::new(db.clone(), &env.storage.data_root);
        let host_admin = HostAdminService::new(db.clone(), HostAdminConfig::from_process());
        let ws_hub = WsHub::new(WS_CHANNEL_CAPACITY);
        let ws_tx = ws_hub.sender();
        let teamspeak_video = TeamSpeakVideoAdapter::new(teamspeak.clone(), ws_tx.clone());
        let discord_video = DiscordVideoAdapter::new(ws_tx.clone());
        let media_video = VideoDistributor::new();
        media_video.register(Arc::new(BrowserVideoAdapter::new()) as Arc<dyn VideoOutputAdapter>);
        media_video.register(Arc::new(teamspeak_video.clone()) as Arc<dyn VideoOutputAdapter>);
        media_video.register(Arc::new(discord_video.clone()) as Arc<dyn VideoOutputAdapter>);
        let diagnostic_tx = ws_tx.clone();
        voice.set_diagnostic_observer(move |diagnostic, fallback_provider| {
            let _ = diagnostic_tx.send(WsEnvelope::new(
                "voice_triggers.diagnostic",
                serde_json::json!({
                    "diagnostic": diagnostic, "fallbackProvider": fallback_provider,
                }),
            ));
        });
        Ok(Self {
            failed_accelerators: Arc::default(),
            capabilities,
            env: Arc::new(env),
            db,
            auth,
            settings,
            teamspeak,
            discord,
            auto_channel,
            queue,
            playback,
            media_audio,
            media_video,
            now_playing,
            video_player,
            teamspeak_video,
            discord_video,
            torrent,
            prefetch,
            voice,
            host_admin,
            diagnostics: DiagnosticsService::new(),
            ws_hub,
            ws_tx,
        })
    }

    pub fn broadcast(&self, event_type: impl Into<String>, payload: serde_json::Value) {
        let event_name = event_type.into();
        if event_name == "playback.progress"
            && let Some(progress_ms) = payload
                .get("progressMs")
                .and_then(serde_json::Value::as_u64)
        {
            let duration_ms = payload
                .get("durationMs")
                .and_then(serde_json::Value::as_u64)
                .filter(|&d| d > 0);
            self.now_playing
                .update_audio_progress(progress_ms, duration_ms);
        } else if event_name == "video:progress"
            && let Some(pos_secs) = payload.get("position").and_then(serde_json::Value::as_f64)
            && pos_secs.is_finite()
            && pos_secs >= 0.0
        {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let position_ms = (pos_secs * 1000.0).round() as u64;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let duration_ms = payload
                .get("duration")
                .and_then(serde_json::Value::as_f64)
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(|d| (d * 1000.0).round() as u64);
            self.now_playing
                .update_video_progress(position_ms, duration_ms);
        }
        let _ = self.ws_hub.publish(event_name, payload);
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        health::health,
        health::ready,
        auth::login,
        auth::logout,
        auth::me,
        settings::get_settings,
        settings::patch_settings,
        settings::get_auto_channel_settings,
        settings::patch_auto_channel_settings,
        settings::get_auto_channel_status,
        events::list_events,
        events::create_event,
        events::update_event,
        events::delete_event,
        history::list_history,
        overview::get_overview,
        queue::list_queue,
        queue::reorder_queue,
        queue::shuffle_queue,
        queue::remove_queue_item,
        queue::clear_queue,
        soundboard::list_sounds,
        soundboard::get_sound,
        soundboard::upload_sound,
        soundboard::update_sound,
        soundboard::delete_sound,
        soundboard::stream_sound,
        soundboard::list_commands,
        soundboard::get_command,
        soundboard::create_command,
        soundboard::update_command,
        soundboard::delete_command,
        teamspeak::bot_status,
        teamspeak::bot_connect,
        teamspeak::bot_disconnect,
        teamspeak::bot_reconnect,
        teamspeak::bot_join,
        teamspeak::bot_leave,
        teamspeak::get_bot_avatar,
        teamspeak::update_bot_avatar,
        teamspeak::delete_bot_avatar,
        teamspeak::list_channels,
        teamspeak::list_users,
        audio::execute_command,
        audio::playback_status,
        audio::playback_queue,
        audio::play_sound,
        audio::stop_playback,
        audio::skip_playback,
        audio::pause_playback,
        audio::resume_playback,
        audio::shuffle_playback,
        audio::previous_playback,
        audio::cycle_repeat,
        audio::seek_playback,
        audio::set_volume,
        audio::set_music_volume,
        audio::clear_playback_queue,
        audio::remove_playback_queue_item,
        music::search_music,
        music::resolve_music,
        music::queue_music,
        music::list_playlists,
        music::create_playlist,
        music::get_playlist,
        music::add_playlist_track,
        music::delete_playlist,
        music::list_favorites,
        music::add_favorite,
        music::delete_favorite,
        music::music_history,
        video::list_videos,
        video::upload_video,
        video::search_videos,
        video::get_video,
        video::update_video,
        video::delete_video,
        video::video_thumbnail,
        video::list_video_queue,
        video::enqueue_video,
        video::reorder_video_queue,
        video::remove_video_queue_item,
        video::clear_video_queue,
        video::list_video_history,
        video::video_player_status,
        video::play_video,
        video::seek_video,
        video::video_volume,
        video::stop_video,
        video::pause_video,
        video::resume_video,
        video::next_video,
        video::previous_video,
        video::shuffle_video,
        video::repeat_video,
        video::resolve_torrent,
        video::list_torrent_files,
        voice_triggers::list_models,
        voice_triggers::install_model,
        voice_triggers::install_external_model,
        voice_triggers::cancel_model,
        voice_triggers::import_kws_model,
        voice_triggers::preview_kws_sample,
        voice_triggers::delete_model,
        voice_triggers::get_voice_settings,
        voice_triggers::patch_voice_settings,
        voice_triggers::get_voice_status,
        voice_triggers::get_voice_providers,
        voice_triggers::get_voice_engine_providers,
        voice_triggers::get_voice_provider_config,
        voice_triggers::update_voice_provider_config,
        voice_triggers::get_voice_engine_sessions,
        voice_triggers::synthesize_standalone_tts,
        voice_triggers::transcribe_standalone_stt,
        voice_triggers::test_standalone_kws,
        voice_triggers::list_action_templates,
        voice_triggers::preview_tts_template,
        voice_triggers::get_model_storage_summary,
        voice_triggers::switch_active_voice_model,
        voice_triggers::list_voice_triggers,
        voice_triggers::create_voice_trigger,
        voice_triggers::update_voice_trigger,
        voice_triggers::delete_voice_trigger,
        voice_triggers::duplicate_voice_trigger,
        voice_triggers::simulate_voice_trigger,
        voice_triggers::list_voice_history,
        diagnostics::get_diagnostics,
        diagnostics::get_diagnostics_history,
        diagnostics::get_diagnostics_logs,
        diagnostics::export_diagnostics,
        diagnostics::get_prometheus_metrics,
        diagnostics::get_otel_metrics,
        now_playing::stream_now_playing_audio,
        now_playing::stream_now_playing_video,
        now_playing::get_now_playing_video_diagnostics,
        now_playing::create_video_offer,
        now_playing::apply_video_answer,
        now_playing::add_video_ice_candidate,
        now_playing::remove_video_viewer,
        discord::get_status,
        discord::join_channel,
        discord::leave_channel,
        activity::get_activity_config,
        activity::exchange_activity_token,
        activity::refresh_activity_token,
        activity::revoke_activity_token,
        activity::get_activity_session,
        activity::stream_activity_media,
        host_admin::get_overview,
        host_admin::get_status,
        host_admin::get_network,
        host_admin::get_disk,
        host_admin::get_containers,
        host_admin::get_container_logs,
        host_admin::post_container_control,
        host_admin::get_dns,
        host_admin::post_dns_sync,
        host_admin::get_audit,
    ),
    components(schemas(
        health::HealthResponse,
        health::ReadyResponse,
        auth::LoginRequest,
        auth::AuthUserResponse,
        auth::OkResponse,
        settings::SettingsSnapshot,
        settings::SettingsPatchRequest,
        crate::domain::auto_channel::AutoChannelState,
        crate::domain::auto_channel::AutoChannelStatusSnapshot,
        teamspeak::BotStatusResponse,
        teamspeak::BotAvatarResponse,
        teamspeak::JoinChannelRequest,
        crate::infrastructure::teamspeak::client::BotStatus,
        crate::infrastructure::teamspeak::client::TsChannel,
        crate::infrastructure::teamspeak::client::TsUser,
        events::CreateEventRequest,
        events::UpdateEventRequest,
        queue::ReorderQueueRequest,
        overview::OverviewCounts,
        overview::OverviewResponse,
        crate::infrastructure::db::DatabaseMetricsSnapshot,
        soundboard::UpdateSoundRequest,
        soundboard::CreateCommandRequest,
        soundboard::UpdateCommandRequest,
        crate::config::settings::ApplicationSettings,
        crate::config::settings::AutoChannelSettings,
        crate::config::settings::SelectionStrategy,
        crate::infrastructure::repositories::events::EventTrigger,
        crate::infrastructure::repositories::soundboard::Sound,
        crate::infrastructure::repositories::soundboard::Command,
        crate::shared::pagination::PaginationMeta,
        crate::shared::error::ErrorBody,
        crate::domain::now_playing::NowPlayingMediaType,
        crate::domain::now_playing::NowPlayingState,
        crate::domain::now_playing::NowPlayingTransport,
        crate::domain::now_playing::NowPlayingSnapshot,
        now_playing::BrowserIceServer,
        now_playing::BrowserVideoOfferResponse,
        now_playing::BrowserVideoAnswerRequest,
        now_playing::BrowserVideoIceRequest,
        now_playing::NowPlayingVideoDiagnosticsResponse,
        crate::infrastructure::media::webm_stream::WebmStreamMetrics,
        discord::DiscordJoinBody,
        crate::infrastructure::discord::DiscordStatus,
        crate::infrastructure::discord::DiscordGuildInfo,
        crate::infrastructure::discord::DiscordVoiceChannelInfo,
        activity::ActivityConfigResponse,
        activity::ActivityTokenExchangeRequest,
        activity::ActivityViewerUser,
        activity::ActivityScope,
        activity::ActivityTokenExchangeResponse,
        activity::ActivityTokenRefreshResponse,
        activity::ActivitySessionResponse,
    )),
    info(
        title = "SoundBot API (Rust)",
        version = "0.1.0",
        description = "SoundBot Rust backend API with full TypeScript parity"
    )
)]
pub struct ApiDoc;

pub fn build_router(state: AppState) -> Router {
    let api_router = Router::new()
        .merge(health::routes())
        .merge(auth::routes())
        .merge(settings::routes())
        .merge(events::routes())
        .merge(history::routes())
        .merge(overview::routes())
        .merge(queue::routes())
        .merge(soundboard::routes())
        .merge(teamspeak::routes())
        .merge(discord::routes())
        .merge(activity::routes())
        .merge(host_admin::routes())
        .merge(audio::routes())
        .merge(music::routes())
        .merge(video::routes())
        .merge(voice_triggers::routes())
        .merge(diagnostics::routes())
        .merge(now_playing::routes())
        .route_layer(axum_mw::from_fn_with_state(
            state.clone(),
            middleware::require_auth,
        ))
        .route_layer(axum_mw::from_fn_with_state(
            state.clone(),
            middleware::track_http_telemetry,
        ));

    Router::new()
        .merge(api_router)
        .merge(ws::routes())
        .merge(SwaggerUi::new("/docs").url("/docs/json", ApiDoc::openapi()))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
