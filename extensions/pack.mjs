#!/usr/bin/env node
import { cpSync, mkdirSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(fileURLToPath(import.meta.url));
const shared = join(root, "shared");
const files = [
  "policy.js",
  "api.js",
  "background.js",
  "popup.html",
  "popup.js",
  "options.html",
  "options.js",
  "ui.css",
];

function pack(name, extras = []) {
  const dest = join(root, name);
  mkdirSync(join(dest, "icons"), { recursive: true });
  for (const file of files) cpSync(join(shared, file), join(dest, file));
  for (const file of extras) cpSync(join(shared, file), join(dest, file));
  cpSync(join(shared, "icons"), join(dest, "icons"), { recursive: true });
}

pack("chrome", ["sw.js"]);
pack("edge", ["sw.js"]);
pack("firefox");
console.log("Packed Chrome, Firefox and Edge extensions.");
