# VORTEX architecture

## Responsibilities

The Rust backend owns networking, downloads, scheduling, persistence and file operations. The React frontend only renders state and forwards user actions.

- Frontend to backend: Tauri commands in `src-tauri/src/commands`, wrapped by `src/services/api.ts`.
- Backend to frontend: events in `src-tauri/src/events`. `vortex://telemetry` is emitted every second with the measured throughput. `vortex://state-changed` tells the frontend which data to reload. `vortex://progress` carries live progress for running transfers four times a second.

`DownloadManager` (`engine/manager.rs`) is the single entry point for application logic. Commands stay thin, and the manager talks to the UI through the `EventSink` trait, so it can be tested without Tauri.

## Backend modules

| Module | Purpose |
| --- | --- |
| `commands` | Tauri IPC handlers |
| `engine` | Planning, connection accounting, speed, retry, resume, schedule evaluation, manager |
| `network` | HTTP client, proxy configuration, header parsing |
| `database` | SQLite pool, migrations, models, repository |
| `filesystem` | Filename sanitizing, path confinement, temporary files, SHA-256 |
| `security` | URL and redirect policy, redaction, credential encryption |
| `config` | Application paths and persisted settings |
| `events` | Event names and sinks |
| `utils` | Error type and time helpers |

## Transfers

Each download runs as one Tokio task using a single HTTP connection (`engine/downloader.rs`).

- `add_download` validates and inspects the URL, stores the download and starts it immediately.
- The body is streamed through a 256 KiB buffer into a temporary file beside the destination.
- Once a second, and whenever a transfer stops, the file is flushed to disk and the offset is saved in SQLite. The database therefore never records bytes that are not durable.
- Pause stops the stream and keeps the temporary file. Cancel stops the stream and deletes it.
- Resume sends `Range` and `If-Range`. A `206` response must continue at the saved offset with the same size and ETag. A `200` response, or a server without range support or a validator, restarts from the beginning.
- A failed transfer keeps its partial file, and the user can resume it.
- On completion the length is checked, the SHA-256 is computed and compared with an optional expected value, and the file is renamed into place without overwriting an existing file.
- Add, pause, resume and cancel are serialized by one lock in `DownloadManager`.
- Closing the app pauses running transfers. They stay paused after a restart until the user resumes them.

Segmentation, the queue runner, automatic retries, scheduling and speed limiting are later phases. The related settings are stored but not yet applied to transfers.

## Persistence

SQLite runs in WAL mode with foreign keys enabled. Migrations in `src-tauri/src/database/migrations` are embedded at compile time and applied on startup.

Tables: `downloads`, `download_segments`, `download_categories`, `download_history`, `application_settings`, `scheduled_downloads`, `download_queue`.

- Creating a download inserts its segments, queue entry and history entry in one transaction.
- Status changes and their history entries are written in one transaction.
- Progress checkpoints update the download and its segment together.
- Write transactions use `BEGIN IMMEDIATE` so concurrent transfers do not fail on lock upgrades.
- On startup, downloads left in `connecting` or `downloading` are moved to `paused`.
- `download_history` records the bytes transferred since the previous transition, which feeds the daily traffic chart.
- Timestamps are Unix milliseconds.

The built-in categories are configuration. No downloads are seeded.

## Security

- Only `http` and `https` URLs without embedded credentials are accepted.
- Redirects are followed manually. Each hop is validated: at most 10 hops, no HTTPS to HTTP downgrade, and no redirect from a public host into a private network. Sensitive headers are dropped when the origin changes.
- Filenames are reduced to one safe path component. Paths are resolved inside a validated download folder, and symbolic links are refused.
- Temporary files are created exclusively beside the destination and finalized with a rename.
- Downloaded files are opened only on an explicit user action.
- Secrets are encrypted with AES-256-GCM. The key lives in the OS keyring, or in a user-only file when no keyring is available. Secrets are never returned to the frontend.
- Logged URLs omit credentials and query strings, and authentication headers are redacted.
- If a saved proxy cannot be applied, requests are refused instead of being sent directly.

## Frontend

`src/` is split into `components`, `pages`, `hooks`, `services`, `store`, `types`, `layouts` and `assets`. A Zustand store holds the dashboard snapshot, categories, the rolling speed history and live transfer progress. Pages load their own data with `useQuery` and refresh when a matching `state-changed` event arrives.
