ALTER TABLE downloads ADD COLUMN priority INTEGER NOT NULL DEFAULT 0 CHECK (priority BETWEEN -1 AND 1);

-- Bytes actually received over the network, per UTC day.
CREATE TABLE traffic_daily (
    day         INTEGER PRIMARY KEY NOT NULL,
    downloaded  INTEGER NOT NULL DEFAULT 0 CHECK (downloaded >= 0),
    uploaded    INTEGER NOT NULL DEFAULT 0 CHECK (uploaded >= 0)
);

INSERT INTO traffic_daily (day, downloaded)
SELECT (created_at / 86400000) * 86400000, SUM(bytes)
FROM download_history WHERE bytes > 0 GROUP BY 1;

CREATE UNIQUE INDEX idx_scheduled_download ON scheduled_downloads(download_id);
