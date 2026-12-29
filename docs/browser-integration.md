# Browser integration

VORTEX exposes a small local HTTP API that Chrome, Firefox and Edge extensions can use to hand downloads to the desktop app. The implementation is in `src-tauri/src/browser/mod.rs`.

## Security model

- The API is off by default and listens only on `127.0.0.1`.
- Every request needs `Authorization: Bearer <pairing token>`. The token is 256 random bits, stored encrypted, and can be rotated in Settings.
- The `Origin` header must be a browser-extension origin: `chrome-extension://<id>` (Chrome and Edge) or `moz-extension://<id>` (Firefox). Requests from web pages are rejected.
- The `Host` header must be `127.0.0.1:<port>` or `localhost:<port>`, which blocks DNS rebinding.
- Request bodies are limited to 64 KiB, and at most 30 downloads per minute are accepted.
- By default each download waits for the user's approval in VORTEX. Users can turn on automatic acceptance.
- Cookies sent by an extension are stored encrypted and deleted when the download finishes or is cancelled. They are never shown in the UI or exported.

## Endpoints

### `POST /v1/status`

Returns `{ "app": "VORTEX", "version": "…", "protocol": 1 }`. Use POST so the browser includes the `Origin` header.

### `POST /v1/downloads`

```json
{
  "url": "https://example.com/file.zip",
  "filename": "file.zip",
  "referer": "https://example.com/page",
  "cookies": "name=value; other=value"
}
```

Only `url` is required. Unknown fields are rejected.

| Status | Meaning |
| --- | --- |
| 201 | Download added |
| 202 | Waiting for the user's approval |
| 400 | Invalid payload or URL |
| 401 | Missing or wrong token |
| 403 | Origin or host not allowed |
| 413 | Body too large |
| 422 | The download could not be added |
| 429 | Too many requests |

## Extension outline

An extension would request `downloads`, `cookies` and host permission for `http://127.0.0.1/*`, store the pairing token and port in its options page, and forward intercepted downloads with `fetch` from its background script.
