use serde_json::{Value, json};

use crate::app::AppState;
use crate::domain::history::MediaTarget;
use crate::infrastructure::db::Database;
use crate::infrastructure::repositories::queue::{
    MAX_UNIFIED_QUEUE_SIZE, MediaQueueRecord, MediaQueueRepository,
};
use crate::shared::error::AppResult;
use crate::shared::pagination::{PaginatedResponse, Pagination};

/// Centralized runtime manager for the unified persisted `media_queue`.
///
/// Coordinates atomic SQLite queue mutations, unified WebSocket notifications,
/// and background prefetch synchronization without duplicating queue logic across
/// soundboard, music, video, and voice modules.
#[derive(Debug, Clone)]
pub struct QueueManager {
    repo: MediaQueueRepository,
}

impl QueueManager {
    pub fn new(db: Database) -> Self {
        Self {
            repo: MediaQueueRepository::new(db),
        }
    }

    pub fn repo(&self) -> &MediaQueueRepository {
        &self.repo
    }

    pub fn count(&self) -> AppResult<usize> {
        self.repo.count()
    }

    pub fn enqueue(
        &self,
        state: &AppState,
        record: &MediaQueueRecord,
        front: bool,
    ) -> AppResult<()> {
        self.repo.add(record, front, MAX_UNIFIED_QUEUE_SIZE)?;
        broadcast_queue_changed(state);
        Ok(())
    }

    pub fn dequeue_audio(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.repo.take_next_audio()
    }

    pub fn dequeue_video(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.repo.take_next_video()
    }

    pub fn dequeue_video_for(
        &self,
        target: Option<MediaTarget>,
    ) -> AppResult<Option<MediaQueueRecord>> {
        self.repo.take_next_video_for(target)
    }

    pub fn peek(&self) -> AppResult<Option<MediaQueueRecord>> {
        self.repo.peek()
    }

    pub fn entries(&self) -> AppResult<Vec<MediaQueueRecord>> {
        self.repo.entries()
    }

    pub fn list(&self, pagination: Pagination) -> AppResult<PaginatedResponse<Value>> {
        self.repo.list(pagination)
    }

    pub fn list_for(
        &self,
        pagination: Pagination,
        target: Option<MediaTarget>,
    ) -> AppResult<PaginatedResponse<Value>> {
        self.repo.list_for(pagination, target)
    }

    pub fn list_filtered(
        &self,
        pagination: Pagination,
        target: Option<MediaTarget>,
        kind: Option<&str>,
    ) -> AppResult<PaginatedResponse<Value>> {
        self.repo.list_filtered(pagination, target, kind)
    }

    pub fn remove(&self, state: &AppState, id: &str) -> AppResult<Option<MediaQueueRecord>> {
        let removed = self.repo.remove(id)?;
        broadcast_queue_changed(state);
        Ok(removed)
    }

    pub fn reorder(&self, state: &AppState, ids: &[String]) -> AppResult<()> {
        self.reorder_for(state, ids, None)
    }

    pub fn reorder_for(
        &self,
        state: &AppState,
        ids: &[String],
        target: Option<MediaTarget>,
    ) -> AppResult<()> {
        self.repo.reorder_for(ids, target)?;
        broadcast_queue_changed(state);
        Ok(())
    }

    pub fn shuffle(&self, state: &AppState) -> AppResult<()> {
        self.shuffle_for(state, None)
    }

    pub fn shuffle_for(&self, state: &AppState, target: Option<MediaTarget>) -> AppResult<()> {
        self.repo.shuffle_for(target)?;
        broadcast_queue_changed(state);
        Ok(())
    }

    pub fn clear(&self, state: &AppState) -> AppResult<Vec<MediaQueueRecord>> {
        self.clear_for(state, None)
    }

    pub fn clear_for(
        &self,
        state: &AppState,
        target: Option<MediaTarget>,
    ) -> AppResult<Vec<MediaQueueRecord>> {
        self.clear_filtered(state, target, None)
    }

    pub fn clear_filtered(
        &self,
        state: &AppState,
        target: Option<MediaTarget>,
        kind: Option<&str>,
    ) -> AppResult<Vec<MediaQueueRecord>> {
        let cleared = self.repo.clear_filtered(target, kind)?;
        broadcast_queue_changed(state);
        Ok(cleared)
    }
}

pub fn broadcast_queue_changed(state: &AppState) {
    state.broadcast("queue.updated", json!({}));
    state.broadcast("video:queue", json!({}));
    state.broadcast("playback.queue.updated", json!({}));
    state.prefetch.sync(state);
}
