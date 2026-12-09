use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::infrastructure::db::Database;
use crate::shared::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MusicTrack {
    pub id: i64,
    pub provider: String,
    pub provider_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub thumbnail: Option<String>,
    pub url: String,
    pub playable: i64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewMusicTrack {
    pub provider: String,
    pub provider_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub thumbnail: Option<String>,
    pub url: String,
    pub playable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MusicPlaylist {
    pub id: i64,
    pub name: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MusicPlaylistDetail {
    pub playlist: MusicPlaylist,
    pub tracks: Vec<MusicTrack>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MusicHistoryRow {
    pub id: String,
    pub track_id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub requested_by: String,
    pub status: String,
    pub error_message: Option<String>,
    pub played_at: String,
}

#[derive(Debug, Clone)]
pub struct MusicRepository {
    db: Database,
}

impl MusicRepository {
    pub fn new(db: Database) -> Self {
        Self { db }
    }

    pub fn save_track(&self, input: &NewMusicTrack) -> AppResult<MusicTrack> {
        let artist = input
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Desconhecido");
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO music_tracks(provider, provider_id, title, artist, album, \
                 duration_ms, thumbnail, url, playable) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
                 ON CONFLICT(provider, provider_id) DO UPDATE SET \
                   title = excluded.title, artist = excluded.artist, album = excluded.album, \
                   duration_ms = excluded.duration_ms, thumbnail = excluded.thumbnail, \
                   url = excluded.url, playable = excluded.playable",
                params![
                    input.provider,
                    input.provider_id,
                    input.title,
                    artist,
                    input.album,
                    input.duration_ms,
                    input.thumbnail,
                    input.url,
                    i64::from(input.playable),
                ],
            )?;
            conn.query_row(
                "SELECT id, provider, provider_id, title, artist, album, duration_ms, \
                 thumbnail, url, playable, created_at \
                 FROM music_tracks WHERE provider = ?1 AND provider_id = ?2",
                params![input.provider, input.provider_id],
                map_track_row,
            )
        })
    }

    pub fn get_track(&self, id: i64) -> AppResult<Option<MusicTrack>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, provider, provider_id, title, artist, album, duration_ms, \
                 thumbnail, url, playable, created_at \
                 FROM music_tracks WHERE id = ?1",
                params![id],
                map_track_row,
            )
            .optional()
        })
    }

    pub fn list_playlists(&self) -> AppResult<Vec<MusicPlaylist>> {
        self.db.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT id, name, created_at FROM music_playlists ORDER BY name")?;
            let rows = stmt
                .query_map([], map_playlist_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn create_playlist(&self, name: &str) -> AppResult<MusicPlaylist> {
        let id = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO music_playlists(name) VALUES (?1)",
                params![name],
            )?;
            Ok(conn.last_insert_rowid())
        })?;
        self.get_playlist_header(id)?
            .ok_or_else(|| AppError::internal("Falha ao carregar playlist criada"))
    }

    pub fn get_playlist_header(&self, id: i64) -> AppResult<Option<MusicPlaylist>> {
        self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT id, name, created_at FROM music_playlists WHERE id = ?1",
                params![id],
                map_playlist_row,
            )
            .optional()
        })
    }

    pub fn get_playlist(&self, id: i64) -> AppResult<MusicPlaylistDetail> {
        let playlist = self
            .get_playlist_header(id)?
            .ok_or_else(|| AppError::not_found("Playlist não encontrada"))?;
        let tracks = self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.provider, t.provider_id, t.title, t.artist, t.album, \
                 t.duration_ms, t.thumbnail, t.url, t.playable, t.created_at \
                 FROM music_playlist_tracks pt \
                 JOIN music_tracks t ON t.id = pt.track_id \
                 WHERE pt.playlist_id = ?1 ORDER BY pt.position ASC",
            )?;
            let rows = stmt
                .query_map(params![id], map_track_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        Ok(MusicPlaylistDetail { playlist, tracks })
    }

    pub fn add_playlist_track(
        &self,
        playlist_id: i64,
        track_id: i64,
        max_size: i64,
    ) -> AppResult<()> {
        self.db.with_app_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM music_playlist_tracks WHERE playlist_id = ?1",
                params![playlist_id],
                |row| row.get(0),
            )?;
            if count >= max_size {
                return Err(AppError::conflict("Limite de faixas na playlist atingido"));
            }
            let next_pos: i64 = conn.query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM music_playlist_tracks WHERE playlist_id = ?1",
                params![playlist_id],
                |row| row.get(0),
            )?;
            conn.execute(
                "INSERT INTO music_playlist_tracks(playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
                params![playlist_id, track_id, next_pos],
            )?;
            Ok(())
        })
    }

    pub fn delete_playlist(&self, id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute("DELETE FROM music_playlists WHERE id = ?1", params![id])?;
            Ok(())
        })
    }

    pub fn list_favorites(&self) -> AppResult<Vec<MusicTrack>> {
        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.provider, t.provider_id, t.title, t.artist, t.album, \
                 t.duration_ms, t.thumbnail, t.url, t.playable, t.created_at \
                 FROM music_favorites f JOIN music_tracks t ON t.id = f.track_id \
                 ORDER BY f.created_at DESC",
            )?;
            let rows = stmt
                .query_map([], map_track_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn add_favorite(&self, track_id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO music_favorites(track_id) VALUES (?1)",
                params![track_id],
            )?;
            Ok(())
        })
    }

    pub fn delete_favorite(&self, track_id: i64) -> AppResult<()> {
        self.db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM music_favorites WHERE track_id = ?1",
                params![track_id],
            )?;
            Ok(())
        })
    }

    pub fn history(&self) -> AppResult<Vec<MusicHistoryRow>> {
        let history_repo =
            crate::infrastructure::repositories::history::HistoryRepository::new(self.db.clone());
        let page = history_repo.paginate(
            crate::shared::pagination::Pagination {
                page: 1,
                limit: 100,
                offset: 0,
            },
            &crate::domain::history::HistoryFilter {
                category: Some(crate::domain::history::HistoryCategory::Music),
                ..Default::default()
            },
        )?;
        Ok(page
            .data
            .into_iter()
            .map(|entry| {
                let track_id = entry
                    .metadata
                    .get("track_id")
                    .and_then(serde_json::Value::as_i64)
                    .or_else(|| entry.resource_id.as_deref().and_then(|s| s.parse().ok()))
                    .unwrap_or(0);
                MusicHistoryRow {
                    id: entry.id,
                    track_id,
                    title: entry.title,
                    artist: entry.artist,
                    requested_by: entry.requested_by,
                    status: entry.status,
                    error_message: entry.error_message,
                    played_at: entry.created_at,
                }
            })
            .collect())
    }
}

fn map_track_row(row: &Row<'_>) -> rusqlite::Result<MusicTrack> {
    Ok(MusicTrack {
        id: row.get(0)?,
        provider: row.get(1)?,
        provider_id: row.get(2)?,
        title: row.get(3)?,
        artist: row.get(4)?,
        album: row.get(5)?,
        duration_ms: row.get(6)?,
        thumbnail: row.get(7)?,
        url: row.get(8)?,
        playable: row.get(9)?,
        created_at: row.get(10)?,
    })
}

fn map_playlist_row(row: &Row<'_>) -> rusqlite::Result<MusicPlaylist> {
    Ok(MusicPlaylist {
        id: row.get(0)?,
        name: row.get(1)?,
        created_at: row.get(2)?,
    })
}
