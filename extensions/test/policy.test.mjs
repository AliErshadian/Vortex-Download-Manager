import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const shared = join(dirname(fileURLToPath(import.meta.url)), "..", "shared");

function load() {
  const context = { URL, globalThis: {} };
  context.globalThis = context;
  vm.createContext(context);
  vm.runInContext(readFileSync(join(shared, "policy.js"), "utf8"), context);
  vm.runInContext(readFileSync(join(shared, "api.js"), "utf8"), context);
  return context;
}

test("accepts ordinary http downloads and rejects credentials", () => {
  const { VortexPolicy } = load();
  assert.equal(VortexPolicy.isAllowedDownloadUrl("https://example.com/file.zip"), true);
  assert.equal(VortexPolicy.isAllowedDownloadUrl("https://user:pass@example.com/file.zip"), false);
  assert.equal(VortexPolicy.isAllowedDownloadUrl("file:///tmp/a"), false);
  assert.equal(VortexPolicy.isAllowedDownloadUrl("blob:https://example.com/1"), false);
});

test("skips streaming, DRM and non-download schemes", () => {
  const { VortexPolicy } = load();
  assert.equal(VortexPolicy.skipReason({ url: "https://cdn.example/video.m3u8" }), "streaming-media");
  assert.equal(VortexPolicy.skipReason({ url: "https://cdn.example/manifest.mpd" }), "streaming-media");
  assert.equal(VortexPolicy.skipReason({ url: "https://cdn.example/play?widevine=1" }), "protected-media");
  assert.equal(VortexPolicy.skipReason({ url: "blob:https://example.com/abc" }), "unsupported-scheme");
  assert.equal(VortexPolicy.skipReason({ url: "https://example.com/app.zip" }), null);
});

test("builds a payload with only documented fields", () => {
  const { VortexApi } = load();
  const payload = VortexApi.buildPayload({
    url: "https://example.com/a.zip",
    filename: "/tmp/Downloads/a.zip",
    referer: "https://example.com/page",
    cookies: "sid=1",
  });
  assert.equal(payload.url, "https://example.com/a.zip");
  assert.equal(payload.filename, "a.zip");
  assert.equal(payload.referer, "https://example.com/page");
  assert.equal(payload.cookies, "sid=1");
  assert.equal(Object.keys(payload).sort().join(","), "cookies,filename,referer,url");
});

test("drops an unsafe referer instead of sending it", () => {
  const { VortexApi } = load();
  const payload = VortexApi.buildPayload({
    url: "https://example.com/a.zip",
    referer: "chrome://downloads",
  });
  assert.equal(payload.referer, undefined);
});
