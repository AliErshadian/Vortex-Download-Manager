use std::collections::HashMap;

use sqlx::{Sqlite, SqlitePool, Transaction};

use super::models::*;
use crate::utils::time::now_ms;
use crate::utils::{Result, VortexError};

/// All SQL lives here. Multi-step writes run inside a single transaction.
#[derive(Clone)]
pub struct Repository {
    pool: SqlitePool,
}

impl Repository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    // ---- downloads -------------------------------------------------------

    /// Inserts a queued download together with its segments, queue slot and
    /// history entry.
    pub async fn create_download(
        &self,
        new: &NewDownload,
        segments: &[(i64, i64)],
    ) -> Result<Download> {
        let now = now_ms();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO downloads (id, url, filename, save_dir, status, total_bytes, content_type,
                etag, last_modified, accept_ranges, sha256_expected, category_id, max_connections,
                created_at, updated_at)
             VALUES (?, ?, ?, ?, 'queued', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&new.id)
        .bind(&new.url)
        .bind(&new.filename)
        .bind(&new.save_dir)
        .bind(new.total_bytes)
        .bind(&new.content_type)
        .bind(&new.etag)
        .bind(&new.last_modified)
        .bind(new.accept_ranges)
        .bind(&new.sha256_expected)
        .bind(&new.category_id)
        .bind(new.max_connections)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        for (index, (start, end)) in segments.iter().enumerate() {
            sqlx::query(
                "INSERT INTO download_segments (download_id, segment_index, start_byte, end_byte, updated_at)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(&new.id)
            .bind(index as i64)
            .bind(start)
            .bind(end)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "INSERT INTO download_queue (download_id, position, enqueued_at)
             VALUES (?, (SELECT COALESCE(MAX(position) + 1, 0) FROM download_queue), ?)",
        )
        .bind(&new.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        insert_history(&mut tx, &new.id, &new.filename, "created", 0, None).await?;
        tx.commit().await?;
        self.get_download(&new.id).await
    }

    pub async fn get_download(&self, id: &str) -> Result<Download> {
        sqlx::query_as::<_, Download>("SELECT * FROM downloads WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| VortexError::NotFound("download".into()))
    }

    pub async fn list_downloads(
        &self,
        filter: DownloadFilter,
        limit: i64,
    ) -> Result<Vec<Download>> {
        let sql = match filter {
            DownloadFilter::All => "SELECT * FROM downloads ORDER BY created_at DESC LIMIT ?",
            DownloadFilter::Active => {
                "SELECT * FROM downloads WHERE status IN ('connecting', 'downloading', 'paused')
                 ORDER BY updated_at DESC LIMIT ?"
            }
            DownloadFilter::Queued => {
                "SELECT d.* FROM downloads d LEFT JOIN download_queue q ON q.download_id = d.id
                 WHERE d.status = 'queued'
                 ORDER BY COALESCE(q.priority, 0) DESC, COALESCE(q.position, 0) ASC LIMIT ?"
            }
            DownloadFilter::Completed => {
                "SELECT * FROM downloads WHERE status = 'completed'
                 ORDER BY COALESCE(completed_at, updated_at) DESC LIMIT ?"
            }
            DownloadFilter::Failed => {
                "SELECT * FROM downloads WHERE status = 'failed' ORDER BY updated_at DESC LIMIT ?"
            }
        };
        Ok(sqlx::query_as::<_, Download>(sql)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn counts(&self) -> Result<DownloadCounts> {
        Ok(sqlx::query_as::<_, DownloadCounts>(
            "SELECT COUNT(*) AS total,
                COALESCE(SUM(status IN ('connecting', 'downloading')), 0) AS active,
                COALESCE(SUM(status = 'queued'), 0) AS queued,
                COALESCE(SUM(status = 'paused'), 0) AS paused,
                COALESCE(SUM(status = 'completed'), 0) AS completed,
                COALESCE(SUM(status = 'failed'), 0) AS failed,
                COALESCE(SUM(status = 'cancelled'), 0) AS cancelled,
                COALESCE(SUM(downloaded_bytes), 0) AS downloaded_bytes
             FROM downloads",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    /// Changes a download's status and records the transition atomically.
    pub async fn set_status(
        &self,
        id: &str,
        status: DownloadStatus,
        event: &str,
        detail: Option<&str>,
    ) -> Result<Download> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = sqlx::query_as::<_, Download>("SELECT * FROM downloads WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| VortexError::NotFound("download".into()))?;
        if current.status == DownloadStatus::Completed {
            return Err(VortexError::InvalidState(
                "the download is already complete".into(),
            ));
        }
        transition(&mut tx, &current, status, event, detail).await?;
        tx.commit().await?;
        self.get_download(id).await
    }

    /// Marks downloads interrupted by a crash or shutdown as paused.
    pub async fn recover_interrupted(&self) -> Result<Vec<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let interrupted = sqlx::query_as::<_, Download>(
            "SELECT * FROM downloads WHERE status IN ('connecting', 'downloading')",
        )
        .fetch_all(&mut *tx)
        .await?;
        for download in &interrupted {
            transition(
                &mut tx,
                download,
                DownloadStatus::Paused,
                "interrupted",
                Some("Interrupted when VORTEX closed"),
            )
            .await?;
            sqlx::query(
                "UPDATE download_segments SET status = 'pending', updated_at = ?
                 WHERE download_id = ? AND status = 'active'",
            )
            .bind(now_ms())
            .bind(&download.id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(interrupted.into_iter().map(|d| d.id).collect())
    }

    /// Persists segment offsets and the derived download total together.
    pub async fn checkpoint_progress(&self, id: &str, offsets: &[(i64, i64)]) -> Result<()> {
        let now = now_ms();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (index, bytes) in offsets {
            let updated = sqlx::query(
                "UPDATE download_segments SET downloaded_bytes = ?, updated_at = ?
                 WHERE download_id = ? AND segment_index = ? AND ? <= end_byte - start_byte + 1",
            )
            .bind(bytes)
            .bind(now)
            .bind(id)
            .bind(index)
            .bind(bytes)
            .execute(&mut *tx)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(VortexError::InvalidInput(format!(
                    "invalid offset for segment {index}"
                )));
            }
        }
        sqlx::query(
            "UPDATE downloads SET downloaded_bytes =
                (SELECT COALESCE(SUM(downloaded_bytes), 0) FROM download_segments WHERE download_id = ?),
                updated_at = ?
             WHERE id = ?",
        )
        .bind(id)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records the response metadata for a single-connection transfer and
    /// resets the segment layout to one range starting at `offset`.
    pub async fn begin_transfer(
        &self,
        id: &str,
        meta: &TransferMetadata,
        offset: i64,
    ) -> Result<Download> {
        let now = now_ms();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "UPDATE downloads SET final_url = ?, temp_path = ?, total_bytes = ?, downloaded_bytes = ?,
                content_type = COALESCE(?, content_type), etag = ?, last_modified = ?, accept_ranges = ?,
                updated_at = ?
             WHERE id = ?",
        )
        .bind(&meta.final_url)
        .bind(&meta.temp_path)
        .bind(meta.total_bytes)
        .bind(offset)
        .bind(&meta.content_type)
        .bind(&meta.etag)
        .bind(&meta.last_modified)
        .bind(meta.accept_ranges)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM download_segments WHERE download_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if let Some(total) = meta.total_bytes.filter(|t| *t > 0) {
            sqlx::query(
                "INSERT INTO download_segments
                    (download_id, segment_index, start_byte, end_byte, downloaded_bytes, status, updated_at)
                 VALUES (?, 0, 0, ?, ?, 'active', ?)",
            )
            .bind(id)
            .bind(total - 1)
            .bind(offset)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        let current = fetch_in(&mut tx, id).await?;
        transition(
            &mut tx,
            &current,
            DownloadStatus::Downloading,
            "started",
            None,
        )
        .await?;
        tx.commit().await?;
        self.get_download(id).await
    }

    /// Records metadata and the segment layout for a segmented transfer.
    pub async fn begin_segmented(
        &self,
        id: &str,
        meta: &TransferMetadata,
        layout: &[SegmentState],
    ) -> Result<Download> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "UPDATE downloads SET final_url = ?, temp_path = ?, total_bytes = ?,
                content_type = COALESCE(?, content_type), etag = ?, last_modified = ?, accept_ranges = 1
             WHERE id = ?",
        )
        .bind(&meta.final_url)
        .bind(&meta.temp_path)
        .bind(meta.total_bytes)
        .bind(&meta.content_type)
        .bind(&meta.etag)
        .bind(&meta.last_modified)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        write_layout(&mut tx, id, layout).await?;
        let current = fetch_in(&mut tx, id).await?;
        transition(
            &mut tx,
            &current,
            DownloadStatus::Downloading,
            "started",
            None,
        )
        .await?;
        tx.commit().await?;
        self.get_download(id).await
    }

    /// Replaces the stored segment layout and the derived total atomically.
    pub async fn checkpoint_layout(&self, id: &str, layout: &[SegmentState]) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        write_layout(&mut tx, id, layout).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Discards all recorded progress so the next attempt starts over.
    pub async fn reset_progress(&self, id: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM download_segments WHERE download_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE downloads SET downloaded_bytes = 0, updated_at = ? WHERE id = ?")
            .bind(now_ms())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_auto_resume(&self, id: &str, enabled: bool) -> Result<()> {
        sqlx::query("UPDATE downloads SET auto_resume = ? WHERE id = ?")
            .bind(enabled)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Downloads that were running when VORTEX last stopped.
    pub async fn auto_resumable(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM downloads WHERE auto_resume = 1 AND status IN ('paused', 'queued')
             ORDER BY created_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Persists the durable offset of a single-connection transfer.
    pub async fn checkpoint_stream(&self, id: &str, bytes: i64) -> Result<()> {
        let now = now_ms();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = sqlx::query(
            "UPDATE downloads SET downloaded_bytes = ?, updated_at = ?
             WHERE id = ? AND (total_bytes IS NULL OR ? <= total_bytes)",
        )
        .bind(bytes)
        .bind(now)
        .bind(id)
        .bind(bytes)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(VortexError::InvalidInput("invalid progress offset".into()));
        }
        sqlx::query(
            "UPDATE download_segments SET downloaded_bytes = ?, updated_at = ?
             WHERE download_id = ? AND segment_index = 0",
        )
        .bind(bytes)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Marks a transfer complete with its final filename and checksum.
    pub async fn complete_download(
        &self,
        id: &str,
        filename: &str,
        bytes: i64,
        sha256: &str,
    ) -> Result<Download> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "UPDATE downloads SET filename = ?, total_bytes = ?, downloaded_bytes = ?,
                sha256_actual = ?, temp_path = NULL WHERE id = ?",
        )
        .bind(filename)
        .bind(bytes)
        .bind(bytes)
        .bind(sha256)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE download_segments SET downloaded_bytes = end_byte - start_byte + 1,
                status = 'completed', updated_at = ? WHERE download_id = ?",
        )
        .bind(now_ms())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let current = fetch_in(&mut tx, id).await?;
        transition(
            &mut tx,
            &current,
            DownloadStatus::Completed,
            "completed",
            None,
        )
        .await?;
        tx.commit().await?;
        self.get_download(id).await
    }

    /// Filenames claimed by unfinished downloads in `save_dir`.
    pub async fn reserved_filenames(&self, save_dir: &str) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT filename FROM downloads WHERE save_dir = ?
             AND status NOT IN ('completed', 'cancelled')",
        )
        .bind(save_dir)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Stored segments for every unfinished download.
    pub async fn unfinished_segments(&self) -> Result<Vec<DownloadSegment>> {
        Ok(sqlx::query_as::<_, DownloadSegment>(
            "SELECT s.* FROM download_segments s JOIN downloads d ON d.id = s.download_id
             WHERE d.status IN ('connecting', 'downloading', 'paused', 'failed', 'queued')
             ORDER BY s.download_id, s.start_byte",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Extra per-download data stored right after creation.
    pub async fn set_request_details(
        &self,
        id: &str,
        headers_json: &str,
        temp_dir: Option<&str>,
        sealed: Option<&str>,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE downloads SET request_headers = ?, temp_dir = ? WHERE id = ?")
            .bind(headers_json)
            .bind(temp_dir)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if let Some(sealed) = sealed {
            sqlx::query(
                "INSERT INTO download_credentials (download_id, sealed, created_at) VALUES (?, ?, ?)",
            )
            .bind(id)
            .bind(sealed)
            .bind(now_ms())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn credentials(&self, id: &str) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT sealed FROM download_credentials WHERE download_id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub async fn set_detected_type(
        &self,
        id: &str,
        kind: &str,
        category: Option<&str>,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE downloads SET detected_type = ?, category_id = COALESCE(category_id, ?) WHERE id = ?",
        )
        .bind(kind)
        .bind(category)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// An existing, non-cancelled download of the same URL.
    pub async fn find_duplicate(&self, url: &str) -> Result<Option<Download>> {
        Ok(sqlx::query_as::<_, Download>(
            "SELECT * FROM downloads WHERE url = ? AND status != 'cancelled'
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(url)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn ids_with_status(&self, status: DownloadStatus) -> Result<Vec<String>> {
        Ok(
            sqlx::query_scalar("SELECT id FROM downloads WHERE status = ? ORDER BY created_at")
                .bind(status)
                .fetch_all(&self.pool)
                .await?,
        )
    }

    /// Removes a download record. History entries are kept.
    pub async fn delete_download(&self, id: &str) -> Result<()> {
        let r = sqlx::query("DELETE FROM downloads WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if r.rows_affected() == 0 {
            return Err(VortexError::NotFound("download".into()));
        }
        Ok(())
    }

    pub async fn clear_history(&self) -> Result<()> {
        sqlx::query("DELETE FROM download_history")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_category_dir(&self, id: &str, dir: Option<&str>) -> Result<()> {
        let r = sqlx::query("UPDATE download_categories SET save_dir = ? WHERE id = ?")
            .bind(dir)
            .bind(id)
            .execute(&self.pool)
            .await?;
        if r.rows_affected() == 0 {
            return Err(VortexError::NotFound("category".into()));
        }
        Ok(())
    }

    pub async fn segments(&self, id: &str) -> Result<Vec<DownloadSegment>> {
        Ok(sqlx::query_as::<_, DownloadSegment>(
            "SELECT * FROM download_segments WHERE download_id = ? ORDER BY segment_index",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn queue(&self) -> Result<Vec<QueueEntry>> {
        Ok(sqlx::query_as::<_, QueueEntry>(
            "SELECT * FROM download_queue ORDER BY priority DESC, position ASC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    /// Adds received bytes to the traffic total of `day`.
    pub async fn add_traffic(&self, day: i64, bytes: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO traffic_daily (day, downloaded) VALUES (?, ?)
             ON CONFLICT(day) DO UPDATE SET downloaded = downloaded + excluded.downloaded",
        )
        .bind(day)
        .bind(bytes)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Bytes transferred per UTC day since `since`.
    pub async fn daily_bytes(&self, since: i64) -> Result<Vec<(i64, i64)>> {
        Ok(sqlx::query_as::<_, (i64, i64)>(
            "SELECT day, downloaded FROM traffic_daily WHERE day >= ? ORDER BY day",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Puts a download in the queue at the end of its priority band.
    pub async fn enqueue(&self, id: &str, event: &str) -> Result<Download> {
        self.enqueue_at(id, event, false).await
    }

    /// Puts a download in the queue, optionally ahead of the others.
    pub async fn enqueue_at(&self, id: &str, event: &str, front: bool) -> Result<Download> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = fetch_in(&mut tx, id).await?;
        if current.status == DownloadStatus::Completed {
            return Err(VortexError::InvalidState(
                "the download is already complete".into(),
            ));
        }
        sqlx::query("DELETE FROM download_queue WHERE download_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if front {
            sqlx::query("UPDATE download_queue SET position = position + 1")
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO download_queue (download_id, position, priority, enqueued_at)
             VALUES (?, CASE WHEN ? THEN 0 ELSE (SELECT COALESCE(MAX(position) + 1, 0) FROM download_queue) END, ?, ?)",
        )
        .bind(id)
        .bind(front)
        .bind(current.priority)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE downloads SET retry_count = 0 WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if current.status != DownloadStatus::Queued {
            transition(&mut tx, &current, DownloadStatus::Queued, event, None).await?;
        }
        tx.commit().await?;
        self.get_download(id).await
    }

    /// Queued downloads in the order they will start.
    pub async fn next_queued(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar(
            "SELECT q.download_id FROM download_queue q JOIN downloads d ON d.id = q.download_id
             WHERE d.status = 'queued' ORDER BY q.priority DESC, q.position ASC",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    pub async fn set_priority(&self, id: &str, priority: i64) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        fetch_in(&mut tx, id).await?;
        sqlx::query("UPDATE downloads SET priority = ?, updated_at = ? WHERE id = ?")
            .bind(priority)
            .bind(now_ms())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE download_queue SET priority = ? WHERE download_id = ?")
            .bind(priority)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Swaps a queued download with its neighbour of the same priority.
    pub async fn move_in_queue(&self, id: &str, up: bool) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let entries = sqlx::query_as::<_, QueueEntry>(
            "SELECT * FROM download_queue ORDER BY priority DESC, position ASC",
        )
        .fetch_all(&mut *tx)
        .await?;
        let index = entries
            .iter()
            .position(|e| e.download_id == id)
            .ok_or_else(|| VortexError::InvalidState("this download is not queued".into()))?;
        let other = if up {
            index.checked_sub(1)
        } else {
            Some(index + 1)
        };
        if let Some(other) = other.and_then(|i| entries.get(i))
            && other.priority == entries[index].priority
        {
            let me = &entries[index];
            for (entry, pos) in [(me, other.position), (other, me.position)] {
                sqlx::query("UPDATE download_queue SET position = ? WHERE download_id = ?")
                    .bind(pos)
                    .bind(&entry.download_id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Records a retry attempt while keeping the download active.
    pub async fn record_retry(&self, id: &str, attempt: i64, reason: &str) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let current = fetch_in(&mut tx, id).await?;
        sqlx::query("UPDATE downloads SET retry_count = ? WHERE id = ?")
            .bind(attempt)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        transition(
            &mut tx,
            &current,
            DownloadStatus::Connecting,
            "retry",
            Some(reason),
        )
        .await?;
        sqlx::query("UPDATE downloads SET error_message = ? WHERE id = ?")
            .bind(reason)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn history(&self, limit: i64) -> Result<Vec<HistoryEntry>> {
        Ok(sqlx::query_as::<_, HistoryEntry>(
            "SELECT * FROM download_history ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?)
    }

    // ---- categories ------------------------------------------------------

    pub async fn categories(&self) -> Result<Vec<Category>> {
        sqlx::query_as::<_, CategoryRow>(
            "SELECT c.*, COUNT(d.id) AS download_count, COALESCE(SUM(d.downloaded_bytes), 0) AS total_bytes
             FROM download_categories c LEFT JOIN downloads d ON d.category_id = c.id
             GROUP BY c.id ORDER BY c.is_builtin DESC, c.created_at, c.name",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(Category::try_from)
        .collect()
    }

    pub async fn create_category(
        &self,
        name: &str,
        extensions: &[String],
        color: &str,
    ) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let result = sqlx::query(
            "INSERT INTO download_categories (id, name, extensions, color, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(name)
        .bind(serde_json::to_string(extensions)?)
        .bind(color)
        .bind(now_ms())
        .execute(&self.pool)
        .await;
        match result {
            Ok(_) => Ok(id),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Err(
                VortexError::InvalidInput("a category with that name already exists".into()),
            ),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn delete_category(&self, id: &str) -> Result<()> {
        let builtin: Option<bool> =
            sqlx::query_scalar("SELECT is_builtin FROM download_categories WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        match builtin {
            None => Err(VortexError::NotFound("category".into())),
            Some(true) => Err(VortexError::InvalidState(
                "built-in categories cannot be deleted".into(),
            )),
            Some(false) => {
                sqlx::query("DELETE FROM download_categories WHERE id = ?")
                    .bind(id)
                    .execute(&self.pool)
                    .await?;
                Ok(())
            }
        }
    }

    // ---- schedules -------------------------------------------------------

    pub async fn create_schedule(
        &self,
        download_id: &str,
        start_at: i64,
        stop_at: Option<i64>,
        recurrence: Recurrence,
    ) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO scheduled_downloads (id, download_id, start_at, stop_at, recurrence, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(download_id)
        .bind(start_at)
        .bind(stop_at)
        .bind(recurrence)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    /// Creates or replaces the schedule of a download.
    pub async fn upsert_schedule(
        &self,
        download_id: &str,
        start_at: i64,
        stop_at: Option<i64>,
        recurrence: Recurrence,
    ) -> Result<String> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM scheduled_downloads WHERE download_id = ?")
            .bind(download_id)
            .execute(&mut *tx)
            .await?;
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO scheduled_downloads (id, download_id, start_at, stop_at, recurrence, created_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(download_id)
        .bind(start_at)
        .bind(stop_at)
        .bind(recurrence)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn set_schedule_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let r = sqlx::query("UPDATE scheduled_downloads SET enabled = ? WHERE id = ?")
            .bind(enabled)
            .bind(id)
            .execute(&self.pool)
            .await?;
        if r.rows_affected() == 0 {
            return Err(VortexError::NotFound("schedule".into()));
        }
        Ok(())
    }

    pub async fn mark_schedule_run(&self, id: &str, at: i64) -> Result<()> {
        sqlx::query("UPDATE scheduled_downloads SET last_run_at = ? WHERE id = ?")
            .bind(at)
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_schedule(&self, id: &str) -> Result<()> {
        let r = sqlx::query("DELETE FROM scheduled_downloads WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if r.rows_affected() == 0 {
            return Err(VortexError::NotFound("schedule".into()));
        }
        Ok(())
    }

    pub async fn schedules(&self) -> Result<Vec<ScheduledDownload>> {
        Ok(sqlx::query_as::<_, ScheduledDownload>(
            "SELECT s.*, d.filename FROM scheduled_downloads s
             JOIN downloads d ON d.id = s.download_id ORDER BY s.start_at",
        )
        .fetch_all(&self.pool)
        .await?)
    }

    // ---- settings --------------------------------------------------------

    /// Non-secret settings only.
    pub async fn settings(&self) -> Result<HashMap<String, String>> {
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT key, value FROM application_settings WHERE is_secret = 0",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().collect())
    }

    pub async fn save_settings(&self, values: &[(&str, String)]) -> Result<()> {
        let now = now_ms();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for (key, value) in values {
            upsert_setting(&mut tx, key, value, false, now).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn secret(&self, key: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT value FROM application_settings WHERE key = ? AND is_secret = 1",
        )
        .bind(key)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn has_secrets(&self) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM application_settings WHERE is_secret = 1) OR EXISTS(SELECT 1 FROM download_credentials)",
        )
        .fetch_one(&self.pool)
        .await?)
    }

    pub async fn save_secret(&self, key: &str, sealed: Option<&str>) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        match sealed {
            Some(value) => upsert_setting(&mut tx, key, value, true, now_ms()).await?,
            None => {
                sqlx::query("DELETE FROM application_settings WHERE key = ? AND is_secret = 1")
                    .bind(key)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn write_layout(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    layout: &[SegmentState],
) -> Result<()> {
    let now = now_ms();
    sqlx::query("DELETE FROM download_segments WHERE download_id = ?")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    let mut total = 0;
    for (index, seg) in layout.iter().enumerate() {
        let len = seg.end - seg.start + 1;
        if seg.downloaded < 0 || seg.downloaded > len {
            return Err(VortexError::InvalidInput("invalid segment offset".into()));
        }
        let status = if seg.downloaded == len {
            SegmentStatus::Completed
        } else if seg.active {
            SegmentStatus::Active
        } else {
            SegmentStatus::Pending
        };
        sqlx::query(
            "INSERT INTO download_segments
                (download_id, segment_index, start_byte, end_byte, downloaded_bytes, status, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(index as i64)
        .bind(seg.start)
        .bind(seg.end)
        .bind(seg.downloaded)
        .bind(status)
        .bind(now)
        .execute(&mut **tx)
        .await?;
        total += seg.downloaded;
    }
    let updated = sqlx::query(
        "UPDATE downloads SET downloaded_bytes = ?, updated_at = ?
         WHERE id = ? AND (total_bytes IS NULL OR ? <= total_bytes)",
    )
    .bind(total)
    .bind(now)
    .bind(id)
    .bind(total)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(VortexError::InvalidInput("invalid progress offset".into()));
    }
    Ok(())
}

async fn fetch_in(tx: &mut Transaction<'_, Sqlite>, id: &str) -> Result<Download> {
    sqlx::query_as::<_, Download>("SELECT * FROM downloads WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| VortexError::NotFound("download".into()))
}

async fn upsert_setting(
    tx: &mut Transaction<'_, Sqlite>,
    key: &str,
    value: &str,
    secret: bool,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO application_settings (key, value, is_secret, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, is_secret = excluded.is_secret,
            updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value)
    .bind(secret)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn insert_history(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    filename: &str,
    event: &str,
    bytes: i64,
    detail: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO download_history (download_id, filename, event, bytes, detail, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(filename)
    .bind(event)
    .bind(bytes)
    .bind(detail)
    .bind(now_ms())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn transition(
    tx: &mut Transaction<'_, Sqlite>,
    current: &Download,
    status: DownloadStatus,
    event: &str,
    detail: Option<&str>,
) -> Result<()> {
    let now = now_ms();
    let error = (status == DownloadStatus::Failed)
        .then_some(detail)
        .flatten();
    sqlx::query(
        "UPDATE downloads SET status = ?, updated_at = ?, error_message = ?,
            started_at = CASE WHEN ? = 'downloading' THEN COALESCE(started_at, ?) ELSE started_at END,
            completed_at = CASE WHEN ? = 'completed' THEN ? ELSE completed_at END
         WHERE id = ?",
    )
    .bind(status)
    .bind(now)
    .bind(error)
    .bind(status)
    .bind(now)
    .bind(status)
    .bind(now)
    .bind(&current.id)
    .execute(&mut **tx)
    .await?;

    if !status.is_active() && status != DownloadStatus::Completed {
        sqlx::query(
            "UPDATE download_segments SET status = ?, updated_at = ?
             WHERE download_id = ? AND status = 'active'",
        )
        .bind(if status == DownloadStatus::Failed {
            "failed"
        } else {
            "pending"
        })
        .bind(now)
        .bind(&current.id)
        .execute(&mut **tx)
        .await?;
    }

    if status == DownloadStatus::Cancelled {
        sqlx::query("UPDATE downloads SET temp_path = NULL WHERE id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
    }

    if status == DownloadStatus::Connecting {
        sqlx::query("UPDATE downloads SET auto_resume = 1 WHERE id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
    }

    if status != DownloadStatus::Queued {
        sqlx::query("DELETE FROM download_queue WHERE download_id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
    }

    if matches!(
        status,
        DownloadStatus::Completed | DownloadStatus::Cancelled
    ) {
        sqlx::query("DELETE FROM download_credentials WHERE download_id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
    }

    if status.is_terminal() {
        sqlx::query("UPDATE downloads SET auto_resume = 0 WHERE id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM download_queue WHERE download_id = ?")
            .bind(&current.id)
            .execute(&mut **tx)
            .await?;
    }

    // Attribute only bytes not yet recorded by an earlier transition.
    let recorded: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(bytes), 0) FROM download_history WHERE download_id = ?",
    )
    .bind(&current.id)
    .fetch_one(&mut **tx)
    .await?;
    let delta = (current.downloaded_bytes - recorded).max(0);
    insert_history(tx, &current.id, &current.filename, event, delta, detail).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn repo() -> Repository {
        Repository::new(crate::database::connect_in_memory().await.unwrap())
    }

    fn sample(id: &str) -> NewDownload {
        NewDownload {
            id: id.into(),
            url: "https://example.com/file.bin".into(),
            filename: "file.bin".into(),
            save_dir: "/tmp".into(),
            total_bytes: Some(100),
            content_type: None,
            etag: None,
            last_modified: None,
            accept_ranges: true,
            sha256_expected: None,
            category_id: Some("archives".into()),
            max_connections: 2,
        }
    }

    #[tokio::test]
    async fn fresh_database_has_no_downloads() {
        let repo = repo().await;
        let counts = repo.counts().await.unwrap();
        assert_eq!(counts.total, 0);
        assert_eq!(counts.downloaded_bytes, 0);
        assert_eq!(repo.categories().await.unwrap().len(), 6);
        assert!(repo.history(10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn create_is_atomic() {
        let repo = repo().await;
        // The second segment violates a CHECK constraint, rolling everything back.
        assert!(
            repo.create_download(&sample("a"), &[(0, 49), (50, 10)])
                .await
                .is_err()
        );
        assert_eq!(repo.counts().await.unwrap().total, 0);
        assert!(repo.queue().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn progress_recovery_and_completion() {
        let repo = repo().await;
        repo.create_download(&sample("a"), &[(0, 49), (50, 99)])
            .await
            .unwrap();
        assert_eq!(
            repo.list_downloads(DownloadFilter::Queued, 10)
                .await
                .unwrap()
                .len(),
            1
        );

        repo.set_status("a", DownloadStatus::Downloading, "started", None)
            .await
            .unwrap();
        repo.checkpoint_progress("a", &[(0, 50), (1, 10)])
            .await
            .unwrap();
        assert!(
            repo.checkpoint_progress("a", &[(0, 0), (1, 51)])
                .await
                .is_err()
        );
        assert_eq!(repo.segments("a").await.unwrap()[0].downloaded_bytes, 50);

        assert_eq!(
            repo.recover_interrupted().await.unwrap(),
            vec!["a".to_string()]
        );
        let d = repo.get_download("a").await.unwrap();
        assert_eq!(d.status, DownloadStatus::Paused);
        assert_eq!(d.downloaded_bytes, 60);

        repo.checkpoint_progress("a", &[(1, 50)]).await.unwrap();
        let d = repo
            .set_status("a", DownloadStatus::Completed, "completed", None)
            .await
            .unwrap();
        assert!(d.completed_at.is_some());
        assert!(repo.queue().await.unwrap().is_empty());
        let history = repo.history(20).await.unwrap();
        assert_eq!(history.iter().map(|h| h.bytes).sum::<i64>(), 100);
        repo.add_traffic(0, 60).await.unwrap();
        repo.add_traffic(0, 40).await.unwrap();
        assert_eq!(repo.daily_bytes(0).await.unwrap(), vec![(0, 100)]);
        assert!(
            repo.set_status("a", DownloadStatus::Cancelled, "cancelled", None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn categories_settings_and_schedules() {
        let repo = repo().await;
        let id = repo
            .create_category("Books", &["mobi".into()], "#ffffff")
            .await
            .unwrap();
        assert!(repo.create_category("books", &[], "#ffffff").await.is_err());
        assert!(repo.delete_category("video").await.is_err());
        repo.delete_category(&id).await.unwrap();

        repo.save_settings(&[("k", "v".into())]).await.unwrap();
        repo.save_secret("s", Some("sealed")).await.unwrap();
        let settings = repo.settings().await.unwrap();
        assert_eq!(settings.get("k").map(String::as_str), Some("v"));
        assert!(!settings.contains_key("s"));
        assert!(repo.has_secrets().await.unwrap());
        repo.save_secret("s", None).await.unwrap();
        assert!(!repo.has_secrets().await.unwrap());

        repo.create_download(&sample("b"), &[]).await.unwrap();
        repo.create_schedule("b", 1000, Some(2000), Recurrence::Daily)
            .await
            .unwrap();
        assert_eq!(
            repo.schedules().await.unwrap()[0].recurrence,
            Recurrence::Daily
        );
    }

    #[tokio::test]
    async fn persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vortex.db");
        let repo = Repository::new(crate::database::connect(&path).await.unwrap());
        repo.save_settings(&[("k", "v".into())]).await.unwrap();
        repo.close().await;
        let repo = Repository::new(crate::database::connect(&path).await.unwrap());
        assert_eq!(
            repo.settings().await.unwrap().get("k").map(String::as_str),
            Some("v")
        );
    }
}
