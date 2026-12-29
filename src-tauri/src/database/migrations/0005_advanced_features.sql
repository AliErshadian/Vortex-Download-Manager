-- Folder holding this download's temporary file; fixed when the download is created.
ALTER TABLE downloads ADD COLUMN temp_dir TEXT;
-- File type detected from the content.
ALTER TABLE downloads ADD COLUMN detected_type TEXT;

-- Encrypted per-download request secrets (authorization, cookies).
CREATE TABLE download_credentials (
    download_id  TEXT PRIMARY KEY NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    sealed       TEXT NOT NULL,
    created_at   INTEGER NOT NULL
);

CREATE INDEX idx_downloads_url ON downloads(url);
