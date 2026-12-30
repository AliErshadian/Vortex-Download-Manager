# Browser extensions

VORTEX ships unpacked extensions for Chrome, Firefox and Edge. Each one talks only to the paired local API described in [browser-integration.md](browser-integration.md). The desktop app still asks before it starts a download unless you turn on automatic acceptance.

The extensions do not record browsing history, inject scripts into pages, read passwords, or try to play or decrypt protected media. They act when the browser starts a file download, or when you choose **Download with VORTEX** on a link.

## Before you install

1. Start VORTEX.
2. Open **Settings**, turn on **Browser integration**, and save.
3. Leave **Accept browser downloads automatically** off. Each request then waits for **Download** or **Dismiss** in VORTEX.
4. Copy the pairing token. The default local port is `47811`.

The local API stays off until you enable it, listens only on `127.0.0.1`, and rejects requests that lack the token or a browser-extension origin.

## Chrome

1. Open `chrome://extensions`.
2. Turn on **Developer mode**.
3. Choose **Load unpacked** and select the `extensions/chrome` folder from this repository.
4. Open the VORTEX extension, go to **Settings**, paste the pairing token, keep port `47811` unless you changed it, then **Test connection**.

## Edge

1. Open `edge://extensions`.
2. Turn on **Developer mode**.
3. Choose **Load unpacked** and select the `extensions/edge` folder.
4. Pair the extension the same way as Chrome.

## Firefox

1. Open `about:debugging#/runtime/this-firefox`.
2. Choose **Load Temporary Add-on**.
3. Select `extensions/firefox/manifest.json`.
4. Pair the extension from its settings page.

Temporary add-ons unload when Firefox closes. Load the folder again after a restart, or sign a packaged build for permanent install.

## Using the extension

- With intercept on, a file download started in the browser is cancelled locally and offered to VORTEX. Confirm it in the desktop dialog. Dismissing the request in VORTEX drops that intercepted download; start it again from the page if you still want the file.
- Right-click a link and choose **Download with VORTEX** to send one URL without waiting for the browser download UI.
- If VORTEX is closed or rejects the request, the extension restores the browser download when it had intercepted one.
- Streaming playlists (`.m3u8`, `.mpd`) and DRM-related URLs stay in the browser.
- Cookie access is optional. Use **Allow cookie access for download sites** if a logged-in download needs the cookies for that file URL. The extension sends cookies only for the download URL, never a password.

## Rebuild the unpacked folders

Shared sources live in `extensions/shared`. After editing them:

```bash
node extensions/pack.mjs
```

## Tests

```bash
node --test extensions/test/policy.test.mjs
```
