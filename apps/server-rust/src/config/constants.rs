pub const SERVER_PORT: u16 = 3030;

pub const STORAGE_DATABASE_DIR: &str = "database";
pub const STORAGE_DATABASE_FILE: &str = "soundbot.sqlite";
pub const STORAGE_SOUNDS_DIR: &str = "sounds";
pub const STORAGE_IDENTITY_DIR: &str = "identity";
pub const STORAGE_VIDEOS_DIR: &str = "videos";
pub const STORAGE_THUMBNAILS_DIR: &str = "video-thumbnails";

pub const VIDEO_DEFAULT_WIDTH: u32 = 1280;
pub const VIDEO_DEFAULT_HEIGHT: u32 = 720;
pub const VIDEO_DEFAULT_FPS: u32 = 24;
pub const VIDEO_DEFAULT_BITRATE_KBPS: u32 = 2000;
pub const VIDEO_AUDIO_BITRATE_KBPS: u32 = 128;
pub const VIDEO_MAX_UPLOAD_SIZE_MB: u32 = 1024;
pub const VIDEO_BUFFER_SECONDS: u32 = 3;
pub const VIDEO_SEARCH_TIMEOUT_SECONDS: u32 = 15;
pub const VIDEO_STREAM_TIMEOUT_SECONDS: u32 = 20;
pub const VIDEO_MAX_CONCURRENT_STREAMS: usize = 1;
pub const VIDEO_SEARCH_LIMIT: usize = 10;

pub const TORRENT_INACTIVITY_WATCHDOG_MS: u64 = 15_000;
pub const TORRENT_MAX_FILES: usize = 1000;
pub const TORRENT_MAX_PIECES: usize = 262_144;
pub const TORRENT_MAX_PIECE_BYTES: usize = 32 * 1024 * 1024;

pub const DHT_MAX_PERSISTED_NODES: usize = 512;
pub const DHT_MAX_NODE_AGE_DAYS: i64 = 7;
pub const DHT_MAX_NODE_FAILURES: i64 = 3;
