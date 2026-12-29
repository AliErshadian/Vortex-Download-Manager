-- All timestamps are Unix milliseconds. Byte counts are integers.

CREATE TABLE download_categories (
    id          TEXT PRIMARY KEY NOT NULL,
    name        TEXT NOT NULL UNIQUE COLLATE NOCASE,
    extensions  TEXT NOT NULL DEFAULT '[]',
    save_dir    TEXT,
    color       TEXT NOT NULL DEFAULT '#8b7cff',
    icon        TEXT NOT NULL DEFAULT 'folder',
    is_builtin  INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    created_at  INTEGER NOT NULL
);

CREATE TABLE downloads (
    id               TEXT PRIMARY KEY NOT NULL,
    url              TEXT NOT NULL,
    final_url        TEXT,
    filename         TEXT NOT NULL,
    save_dir         TEXT NOT NULL,
    temp_path        TEXT,
    status           TEXT NOT NULL CHECK (status IN
                       ('queued', 'connecting', 'downloading', 'paused',
                        'completed', 'failed', 'cancelled')),
    total_bytes      INTEGER CHECK (total_bytes IS NULL OR total_bytes >= 0),
    downloaded_bytes INTEGER NOT NULL DEFAULT 0 CHECK (downloaded_bytes >= 0),
    content_type     TEXT,
    etag             TEXT,
    last_modified    TEXT,
    accept_ranges    INTEGER NOT NULL DEFAULT 0 CHECK (accept_ranges IN (0, 1)),
    sha256_expected  TEXT,
    sha256_actual    TEXT,
    request_headers  TEXT NOT NULL DEFAULT '{}',
    category_id      TEXT REFERENCES download_categories(id) ON DELETE SET NULL,
    max_connections  INTEGER NOT NULL DEFAULT 1 CHECK (max_connections BETWEEN 1 AND 32),
    retry_count      INTEGER NOT NULL DEFAULT 0 CHECK (retry_count >= 0),
    error_message    TEXT,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    started_at       INTEGER,
    completed_at     INTEGER
);

CREATE INDEX idx_downloads_status ON downloads(status);
CREATE INDEX idx_downloads_created ON downloads(created_at DESC);
CREATE INDEX idx_downloads_category ON downloads(category_id);

-- Inclusive byte ranges; downloaded_bytes is the durable resume offset.
CREATE TABLE download_segments (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    download_id      TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    segment_index    INTEGER NOT NULL CHECK (segment_index >= 0),
    start_byte       INTEGER NOT NULL CHECK (start_byte >= 0),
    end_byte         INTEGER NOT NULL CHECK (end_byte >= start_byte),
    downloaded_bytes INTEGER NOT NULL DEFAULT 0 CHECK (downloaded_bytes >= 0),
    status           TEXT NOT NULL DEFAULT 'pending' CHECK (status IN
                       ('pending', 'active', 'completed', 'failed')),
    updated_at       INTEGER NOT NULL,
    UNIQUE (download_id, segment_index)
);

-- History survives deletion of the download row.
CREATE TABLE download_history (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    download_id  TEXT REFERENCES downloads(id) ON DELETE SET NULL,
    filename     TEXT NOT NULL,
    event        TEXT NOT NULL,
    bytes        INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    detail       TEXT,
    created_at   INTEGER NOT NULL
);

CREATE INDEX idx_history_created ON download_history(created_at DESC);
CREATE INDEX idx_history_download ON download_history(download_id);

CREATE TABLE application_settings (
    key         TEXT PRIMARY KEY NOT NULL,
    value       TEXT NOT NULL,
    is_secret   INTEGER NOT NULL DEFAULT 0 CHECK (is_secret IN (0, 1)),
    updated_at  INTEGER NOT NULL
);

CREATE TABLE scheduled_downloads (
    id           TEXT PRIMARY KEY NOT NULL,
    download_id  TEXT NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    start_at     INTEGER NOT NULL,
    stop_at      INTEGER CHECK (stop_at IS NULL OR stop_at > start_at),
    recurrence   TEXT NOT NULL DEFAULT 'once' CHECK (recurrence IN ('once', 'daily', 'weekly')),
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run_at  INTEGER,
    created_at   INTEGER NOT NULL
);

CREATE INDEX idx_scheduled_start ON scheduled_downloads(enabled, start_at);

CREATE TABLE download_queue (
    download_id  TEXT PRIMARY KEY NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    position     INTEGER NOT NULL CHECK (position >= 0),
    priority     INTEGER NOT NULL DEFAULT 0,
    enqueued_at  INTEGER NOT NULL
);

CREATE INDEX idx_queue_order ON download_queue(priority DESC, position ASC);
