#!/usr/bin/env node
/**
 * Loads the packed Firefox extension, pairs it with a mock of the VORTEX
 * local API, and checks that a browser download is handed off.
 */
import { createServer } from "node:http";
import { spawn } from "node:child_process";

const TOKEN = "b".repeat(64);
const extensionDir = process.argv[2];
const firefoxBin = process.argv[3] || "/tmp/firefox-bin/firefox/firefox";
const geckoBin = process.argv[4] || "/tmp/gecko/geckodriver";
if (!extensionDir) {
  console.error("usage: node firefox-handoff.mjs <extension-dir> [firefox] [geckodriver]");
  process.exit(2);
}

function listen(server) {
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve(server.address().port));
  });
}

function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

const received = [];
const api = createServer(async (req, res) => {
  const origin = req.headers.origin || "";
  const host = req.headers.host || "";
  const auth = req.headers.authorization || "";
  const body = await readBody(req);
  const allowedOrigin = /^moz-extension:\/\/[0-9a-f-]{36}$/.test(origin);
  const cors = allowedOrigin
    ? {
        "access-control-allow-origin": origin,
        "access-control-allow-headers": "authorization, content-type",
        "access-control-allow-methods": "GET, POST",
      }
    : {};
  if (!/^127\.0\.0\.1:\d+$/.test(host) && !/^localhost:\d+$/.test(host)) {
    res.writeHead(403, { "content-type": "application/json" });
    res.end(JSON.stringify({ error: "invalid host" }));
    return;
  }
  if (!allowedOrigin) {
    res.writeHead(403, { "content-type": "application/json" });
    res.end(JSON.stringify({ error: "origin not allowed", origin }));
    return;
  }
  if (req.method === "OPTIONS") {
    res.writeHead(200, cors);
    res.end("{}");
    return;
  }
  if (auth !== `Bearer ${TOKEN}`) {
    res.writeHead(401, { "content-type": "application/json", ...cors });
    res.end(JSON.stringify({ error: "invalid token" }));
    return;
  }
  if (req.method === "POST" && req.url === "/v1/status") {
    res.writeHead(200, { "content-type": "application/json", ...cors });
    res.end(JSON.stringify({ app: "VORTEX", version: "0.6.0", protocol: 1 }));
    return;
  }
  if (req.method === "POST" && req.url === "/v1/downloads") {
    received.push({ origin, payload: JSON.parse(body || "{}") });
    res.writeHead(202, { "content-type": "application/json", ...cors });
    res.end(JSON.stringify({ status: "pending", id: "ff-1" }));
    return;
  }
  res.writeHead(404, { "content-type": "application/json", ...cors });
  res.end(JSON.stringify({ error: "not found" }));
});

const files = createServer((req, res) => {
  if (req.url === "/file.zip") {
    res.writeHead(200, {
      "content-type": "application/zip",
      "content-disposition": 'attachment; filename="file.zip"',
    });
    res.end("PK\u0003\u0004test");
    return;
  }
  if (req.url === "/stream.m3u8") {
    res.writeHead(200, {
      "content-type": "application/vnd.apple.mpegurl",
      "content-disposition": 'attachment; filename="stream.m3u8"',
    });
    res.end("#EXTM3U\n");
    return;
  }
  res.writeHead(200, { "content-type": "text/html" });
  res.end(`<!doctype html><a id="file" href="/file.zip">file</a><a id="stream" href="/stream.m3u8">stream</a>`);
});

const apiPort = await listen(api);
const filePort = await listen(files);
const geckoPort = 4445;

const gecko = spawn(geckoBin, ["--port", String(geckoPort), "--binary", firefoxBin], {
  stdio: ["ignore", "pipe", "pipe"],
  env: { ...process.env, MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1" },
});
let geckoErr = "";
gecko.stderr.on("data", (d) => {
  geckoErr += d.toString();
});

async function wd(method, path, body) {
  const res = await fetch(`http://127.0.0.1:${geckoPort}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await res.json();
  if (!res.ok) throw new Error(JSON.stringify(json));
  return json.value;
}

async function waitFor(fn, timeout = 20000) {
  const start = Date.now();
  let last;
  while (Date.now() - start < timeout) {
    try {
      const value = await fn();
      if (value) return value;
    } catch (err) {
      last = err;
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw last || new Error("timeout");
}

let sessionId;
try {
  await waitFor(async () => {
    try {
      const res = await fetch(`http://127.0.0.1:${geckoPort}/status`);
      return res.ok;
    } catch {
      return false;
    }
  });
  const session = await wd("POST", "/session", {
    capabilities: {
      alwaysMatch: {
        browserName: "firefox",
        "moz:firefoxOptions": {
          binary: firefoxBin,
          args: ["-headless"],
          prefs: {
            "browser.download.folderList": 2,
            "browser.download.manager.showWhenStarting": false,
            "browser.download.alwaysOpenPanel": false,
            "browser.helperApps.neverAsk.saveToDisk": "application/zip,application/octet-stream,application/vnd.apple.mpegurl",
          },
        },
      },
    },
  });
  sessionId = session.sessionId;
  await wd("POST", `/session/${sessionId}/moz/addon/install`, {
    path: extensionDir,
    temporary: true,
  });
  await wd("POST", `/session/${sessionId}/moz/context`, { context: "chrome" });
  const uuids = JSON.parse(
    await wd("POST", `/session/${sessionId}/execute/sync`, {
      script: `return Services.prefs.getCharPref("extensions.webextensions.uuids");`,
      args: [],
    }),
  );
  const uuid = uuids["vortex@vortex-download-manager"];
  if (!uuid) throw new Error("Firefox did not assign an extension UUID");
  await wd("POST", `/session/${sessionId}/moz/context`, { context: "content" });
  await wd("POST", `/session/${sessionId}/url`, { url: `moz-extension://${uuid}/options.html` });
  await waitFor(async () => {
    const ready = await wd("POST", `/session/${sessionId}/execute/sync`, {
      script: `return Boolean(window.browser && document.getElementById("token"));`,
      args: [],
    });
    return ready;
  });
  await wd("POST", `/session/${sessionId}/execute/async`, {
    script: `
      const done = arguments[arguments.length - 1];
      browser.storage.local.set({
        port: arguments[0],
        token: arguments[1],
        intercept: true,
        sendCookies: false,
      }).then(() => done(true), (err) => done(String(err)));
    `,
    args: [apiPort, TOKEN],
  });

  await wd("POST", `/session/${sessionId}/url`, { url: `http://127.0.0.1:${filePort}/` });
  await wd("POST", `/session/${sessionId}/execute/sync`, {
    script: `document.getElementById("file").click(); return true;`,
    args: [],
  });
  await waitFor(() => received.length >= 1);
  const first = received[0];
  if (first.origin !== `moz-extension://${uuid}`) {
    throw new Error(`unexpected origin ${first.origin}`);
  }
  if (first.payload.url !== `http://127.0.0.1:${filePort}/file.zip`) {
    throw new Error(`unexpected url ${first.payload.url}`);
  }
  if (first.payload.filename !== "file.zip") {
    throw new Error(`unexpected filename ${first.payload.filename}`);
  }

  const before = received.length;
  await wd("POST", `/session/${sessionId}/execute/sync`, {
    script: `document.getElementById("stream").click(); return true;`,
    args: [],
  });
  await new Promise((r) => setTimeout(r, 1500));
  if (received.length !== before) {
    throw new Error("streaming playlist was forwarded to VORTEX");
  }

  console.log(JSON.stringify({ ok: true, uuid, origin: first.origin, payload: first.payload }, null, 2));
} catch (err) {
  console.error(err);
  console.error(geckoErr.slice(-2000));
  process.exitCode = 1;
} finally {
  if (sessionId) {
    try {
      await wd("DELETE", `/session/${sessionId}`);
    } catch {
      // Session may already be gone.
    }
  }
  gecko.kill("SIGTERM");
  api.close();
  files.close();
}
