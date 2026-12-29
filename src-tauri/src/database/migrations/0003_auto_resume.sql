-- Set while a transfer is meant to be running, so it can continue after a
-- restart. Cleared when the user pauses or the download ends.
ALTER TABLE downloads ADD COLUMN auto_resume INTEGER NOT NULL DEFAULT 0 CHECK (auto_resume IN (0, 1));
UPDATE downloads SET auto_resume = 1 WHERE status IN ('connecting', 'downloading');
