-- Built-in file categories. These are configuration, not sample data.
INSERT INTO download_categories (id, name, extensions, color, icon, is_builtin, created_at) VALUES
  ('video', 'Video', '["mp4","mkv","avi","mov","webm","m4v"]', '#8b7cff', 'film', 1, CAST(strftime('%s','now') AS INTEGER) * 1000),
  ('audio', 'Audio', '["mp3","flac","wav","aac","ogg","m4a"]', '#f472b6', 'music', 1, CAST(strftime('%s','now') AS INTEGER) * 1000),
  ('images', 'Images', '["png","jpg","jpeg","gif","webp","svg","heic"]', '#34d399', 'image', 1, CAST(strftime('%s','now') AS INTEGER) * 1000),
  ('documents', 'Documents', '["pdf","doc","docx","xls","xlsx","ppt","pptx","txt","epub","csv"]', '#60a5fa', 'file-text', 1, CAST(strftime('%s','now') AS INTEGER) * 1000),
  ('archives', 'Archives', '["zip","rar","7z","tar","gz","xz","bz2"]', '#fbbf24', 'archive', 1, CAST(strftime('%s','now') AS INTEGER) * 1000),
  ('programs', 'Programs', '["exe","msi","dmg","pkg","deb","rpm","appimage","iso","apk"]', '#22d3ee', 'package', 1, CAST(strftime('%s','now') AS INTEGER) * 1000);
