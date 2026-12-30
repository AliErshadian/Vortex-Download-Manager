/* Paired local API client. Always POSTs so the browser sends Origin. */
(function (root) {
  const DEFAULT_PORT = 47811;
  const MAX_BODY_BYTES = 64 * 1024;

  function endpoint(port, path) {
    const n = Number(port);
    if (!Number.isInteger(n) || n < 1024 || n > 65535) {
      throw new Error("Port must be between 1024 and 65535.");
    }
    return `http://127.0.0.1:${n}${path}`;
  }

  function normalizeSettings(raw) {
    const port = Number(raw?.port) || DEFAULT_PORT;
    return {
      port,
      token: String(raw?.token || "").trim(),
      intercept: raw?.intercept !== false,
      sendCookies: raw?.sendCookies !== false,
    };
  }

  async function request(settings, path, payload) {
    const cfg = normalizeSettings(settings);
    if (!cfg.token) {
      const err = new Error("Pair the extension with VORTEX first.");
      err.code = "unpaired";
      throw err;
    }
    const body = payload === undefined ? "" : JSON.stringify(payload);
    if (body.length > MAX_BODY_BYTES) {
      const err = new Error("The download request is too large.");
      err.code = "too-large";
      throw err;
    }
    let response;
    try {
      response = await fetch(endpoint(cfg.port, path), {
        method: "POST",
        headers: {
          Authorization: `Bearer ${cfg.token}`,
          "Content-Type": "application/json",
        },
        body,
      });
    } catch {
      const err = new Error("VORTEX is not reachable. Start the app and enable browser integration.");
      err.code = "offline";
      throw err;
    }
    let data = {};
    try {
      data = await response.json();
    } catch {
      data = {};
    }
    return { status: response.status, data };
  }

  async function status(settings) {
    const result = await request(settings, "/v1/status");
    if (result.status === 200 && result.data?.app === "VORTEX") return result.data;
    const err = new Error(result.data?.error || `VORTEX returned ${result.status}.`);
    err.code = result.status === 401 ? "unauthorized" : "status";
    err.status = result.status;
    throw err;
  }

  function buildPayload({ url, filename, referer, cookies }) {
    if (!root.VortexPolicy.isAllowedDownloadUrl(url)) {
      throw new Error("VORTEX only accepts http and https download links.");
    }
    const payload = { url: root.VortexPolicy.parseHttpUrl(url).toString() };
    const name = root.VortexPolicy.basename(filename);
    if (name) payload.filename = name;
    if (referer && root.VortexPolicy.isSafeReferer(referer)) {
      payload.referer = root.VortexPolicy.parseHttpUrl(referer).toString();
    }
    if (cookies) payload.cookies = cookies;
    const encoded = JSON.stringify(payload);
    if (encoded.length > MAX_BODY_BYTES && payload.cookies) {
      delete payload.cookies;
    }
    return payload;
  }

  async function sendDownload(settings, fields) {
    const payload = buildPayload(fields);
    const result = await request(settings, "/v1/downloads", payload);
    if (result.status === 201 || result.status === 202) {
      return { status: result.status, ...result.data };
    }
    const err = new Error(result.data?.error || `VORTEX returned ${result.status}.`);
    err.code =
      result.status === 401
        ? "unauthorized"
        : result.status === 403
          ? "forbidden"
          : result.status === 429
            ? "busy"
            : "rejected";
    err.status = result.status;
    throw err;
  }

  root.VortexApi = {
    DEFAULT_PORT,
    MAX_BODY_BYTES,
    endpoint,
    normalizeSettings,
    status,
    buildPayload,
    sendDownload,
  };
})(globalThis);
