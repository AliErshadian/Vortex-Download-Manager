#!/usr/bin/env node
/**
 * Loads a packed Chromium extension, pairs it with a mock of the VORTEX
 * local API, and checks that a browser download is handed off with Origin
 * and the pairing token. Also checks that a streaming playlist is left alone.
 */
import { createServer } from "node:http";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawn } from "node:child_process";
import { once } from "node:events";

const TOKEN = "a".repeat(64);
const extensionDir = resolve(process.argv[2] || "");
const browserBin = process.argv[3] || "google-chrome";
if (!process.argv[2]) {
  console.error("usage: node chrome-handoff.mjs <extension-dir> [browser-binary]");
  process.exit(2);
}

function listen(server) {
  return new Promise((resolvePort) => {
    server.listen(0, "127.0.0.1", () => resolvePort(server.address().port));
  });
}

function readBody(req) {
  return new Promise((resolveBody, reject) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => resolveBody(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

const received = [];
const api = createServer(async (req, res) => {
  const origin = req.headers.origin || "";
  const host = req.headers.host || "";
  const auth = req.headers.authorization || "";
  const body = await readBody(req);
  const allowedOrigin = /^chrome-extension:\/\/[a-p]{32}$/.test(origin);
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
    const payload = JSON.parse(body || "{}");
    received.push({ origin, payload });
    res.writeHead(202, { "content-type": "application/json", ...cors });
    res.end(JSON.stringify({ status: "pending", id: "test-1" }));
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
  if (req.url === "/") {
    res.writeHead(200, { "content-type": "text/html" });
    res.end(`<!doctype html><a id="file" href="/file.zip">file</a><a id="stream" href="/stream.m3u8">stream</a>`);
    return;
  }
  res.writeHead(404);
  res.end();
});

const apiPort = await listen(api);
const filePort = await listen(files);
const profile = mkdtempSync(join(tmpdir(), "vortex-chrome-"));
const debugPort = 9223 + Math.floor(Math.random() * 200);

const chrome = spawn(
  browserBin,
  [
    `--user-data-dir=${profile}`,
    "--enable-unsafe-extension-debugging",
    `--remote-debugging-port=${debugPort}`,
    "--disable-gpu",
    "--no-first-run",
    "--no-default-browser-check",
    `--download-default-directory=${profile}`,
    "about:blank",
  ],
  { stdio: ["ignore", "pipe", "pipe"] },
);

let chromeErr = "";
chrome.stderr.on("data", (d) => {
  chromeErr += d.toString();
});

async function waitFor(fn, timeout = 15000) {
  const start = Date.now();
  let last;
  while (Date.now() - start < timeout) {
    try {
      const value = await fn();
      if (value) return value;
    } catch (err) {
      last = err;
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw last || new Error("timeout");
}

async function cdp(wsUrl) {
  const ws = new WebSocket(wsUrl);
  await once(ws, "open");
  let next = 0;
  const pending = new Map();
  ws.addEventListener("message", (event) => {
    const msg = JSON.parse(event.data);
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  });
  const send = (method, params = {}) =>
    new Promise((resolveSend, reject) => {
      const id = ++next;
      pending.set(id, (msg) => {
        if (msg.error) reject(new Error(JSON.stringify(msg.error)));
        else resolveSend(msg.result);
      });
      ws.send(JSON.stringify({ id, method, params }));
    });
  return { ws, send };
}

try {
  const version = await waitFor(async () => {
    const res = await fetch(`http://127.0.0.1:${debugPort}/json/version`);
    if (!res.ok) return null;
    return res.json();
  });
  const browser = await cdp(version.webSocketDebuggerUrl);
  const loaded = await browser.send("Extensions.loadUnpacked", { path: extensionDir });
  const extId = loaded.id;
  await browser.send("Target.createTarget", { url: `chrome-extension://${extId}/options.html` });
  const workerTarget = await waitFor(async () => {
    const list = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
    return list.find((t) => t.type === "service_worker" && t.url === `chrome-extension://${extId}/sw.js`);
  });
  const worker = await cdp(workerTarget.webSocketDebuggerUrl);
  await worker.send("Runtime.enable");
  const stored = await worker.send("Runtime.evaluate", {
    expression: `chrome.storage.local.set(${JSON.stringify({
      port: apiPort,
      token: TOKEN,
      intercept: true,
      sendCookies: false,
    })})`,
    awaitPromise: true,
  });
  if (stored.exceptionDetails) {
    throw new Error(JSON.stringify(stored.exceptionDetails));
  }

  const page = await browser.send("Target.createTarget", { url: `http://127.0.0.1:${filePort}/` });
  const pageInfo = await waitFor(async () => {
    const list = await (await fetch(`http://127.0.0.1:${debugPort}/json/list`)).json();
    return list.find((t) => t.id === page.targetId || t.url === `http://127.0.0.1:${filePort}/`);
  });
  const tab = await cdp(pageInfo.webSocketDebuggerUrl);
  await tab.send("Runtime.enable");
  await waitFor(async () => {
    const ready = await tab.send("Runtime.evaluate", {
      expression: `Boolean(document.getElementById("file"))`,
      returnByValue: true,
    });
    return ready.result?.value;
  });
  await tab.send("Runtime.evaluate", {
    expression: `document.getElementById("file").click()`,
  });

  await waitFor(() => received.length >= 1);
  const first = received[0];
  if (first.origin !== `chrome-extension://${extId}`) {
    throw new Error(`unexpected origin: ${first.origin}`);
  }
  if (first.payload.url !== `http://127.0.0.1:${filePort}/file.zip`) {
    throw new Error(`unexpected url ${first.payload.url}`);
  }
  if (first.payload.filename !== "file.zip") {
    throw new Error(`unexpected filename ${first.payload.filename}`);
  }
  if (first.payload.cookies) {
    throw new Error("cookies were sent even though cookie forwarding was off");
  }

  const before = received.length;
  await tab.send("Runtime.evaluate", {
    expression: `document.getElementById("stream").click()`,
  });
  await new Promise((r) => setTimeout(r, 1500));
  if (received.length !== before) {
    throw new Error("streaming playlist was forwarded to VORTEX");
  }

  console.log(
    JSON.stringify(
      {
        ok: true,
        browser: browserBin,
        extensionId: extId,
        origin: first.origin,
        payload: first.payload,
      },
      null,
      2,
    ),
  );
  browser.ws.close();
  worker.ws.close();
  tab.ws.close();
} catch (err) {
  console.error(err);
  console.error(chromeErr.slice(-2000));
  process.exitCode = 1;
} finally {
  chrome.kill("SIGTERM");
  api.close();
  files.close();
  await new Promise((r) => setTimeout(r, 400));
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {
    // Chrome may still be shutting down.
  }
}
