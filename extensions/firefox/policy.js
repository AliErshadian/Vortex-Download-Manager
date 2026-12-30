/* URL and download filtering for the VORTEX browser extensions. */
(function (root) {
  const MAX_URL_LENGTH = 8192;
  const STREAM_EXT = /\.(m3u8|mpd|ism|isml|f4m)(?:$|[?#])/i;
  const DRM_HINT = /(?:widevine|playready|fairplay|clearkey|license[-_]?server)/i;
  const BLOCKED_SCHEMES = new Set([
    "blob",
    "data",
    "file",
    "filesystem",
    "javascript",
    "chrome",
    "chrome-extension",
    "moz-extension",
    "edge",
    "about",
    "view-source",
  ]);

  function parseHttpUrl(raw) {
    if (typeof raw !== "string") return null;
    const trimmed = raw.trim();
    if (!trimmed || trimmed.length > MAX_URL_LENGTH) return null;
    if (/[\u0000-\u001f\u007f]/.test(trimmed)) return null;
    let url;
    try {
      url = new URL(trimmed);
    } catch {
      return null;
    }
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (!url.hostname) return null;
    if (url.username || url.password) return null;
    return url;
  }

  function isAllowedDownloadUrl(raw) {
    return parseHttpUrl(raw) !== null;
  }

  function isSafeReferer(raw) {
    return parseHttpUrl(raw) !== null;
  }

  function skipReason(item) {
    const url = String(item?.finalUrl || item?.url || "");
    let parsed;
    try {
      parsed = new URL(url);
    } catch {
      return "invalid-url";
    }
    if (BLOCKED_SCHEMES.has(parsed.protocol.replace(":", ""))) {
      return "unsupported-scheme";
    }
    if (!isAllowedDownloadUrl(url)) return "unsupported-url";
    if (STREAM_EXT.test(parsed.pathname) || STREAM_EXT.test(url)) return "streaming-media";
    if (DRM_HINT.test(url)) return "protected-media";
    const mime = String(item?.mime || "").toLowerCase();
    if (
      mime.includes("mpegurl") ||
      mime.includes("dash+xml") ||
      mime === "application/vnd.apple.mpegurl"
    ) {
      return "streaming-media";
    }
    if (item?.byExtensionId) return "other-extension";
    if (item?.incognito) return "incognito";
    return null;
  }

  function basename(path) {
    if (!path) return "";
    const cleaned = String(path).replace(/\\/g, "/");
    const name = cleaned.split("/").pop() || "";
    return name.trim();
  }

  function cookieHeader(cookies) {
    if (!Array.isArray(cookies) || cookies.length === 0) return "";
    return cookies
      .filter((c) => c && c.name)
      .map((c) => `${c.name}=${c.value ?? ""}`)
      .join("; ");
  }

  root.VortexPolicy = {
    MAX_URL_LENGTH,
    parseHttpUrl,
    isAllowedDownloadUrl,
    isSafeReferer,
    skipReason,
    basename,
    cookieHeader,
  };
})(globalThis);
