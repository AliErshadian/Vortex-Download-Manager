# VORTEX architecture

## Responsibilities

The Rust backend owns networking, downloads, scheduling, persistence and file operations. The React frontend only renders state and forwards user actions.

- Frontend to backend: Tauri commands in `src-tauri/src/commands`, wrapped by `src/services/api.ts`.
- Backend to frontend: events in `src-tauri/src/events`. `vortex://telemetry` is emitted every second with the measured throughput. `vortex://state-changed` tells the frontend which data to reload.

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

## Phase 1 scope of the engine

The engine modules contain the foundations later phases build on. `Downloader::plan` validates a URL, inspects the remote file with a HEAD request (falling back to a one-byte range request) and returns a `TransferPlan` with the filename, category and segment layout. No bytes are transferred yet.

`EngineCapabilities.transfers` is `false` in this phase. The UI disables Pause and Resume based on that flag. Cancel, Open file and Open folder are implemented.

## Persistence

SQLite runs in WAL mode with foreign keys enabled. Migrations in `src-tauri/src/database/migrations` are embedded at compile time and applied on startup.

Tables: `downloads`, `download_segments`, `download_categories`, `download_history`, `application_settings`, `scheduled_downloads`, `download_queue`.

- Creating a download inserts its segments, queue entry and history entry in one transaction.
- Status changes and their history entries are written in one transaction.
- Segment offsets are checkpointed together with the download total.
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

`src/` is split into `components`, `pages`, `hooks`, `services`, `store`, `types`, `layouts` and `assets`. A Zustand store holds the dashboard snapshot, categories and the rolling speed history. Pages load their own data with `useQuery` and refresh when a matching `state-changed` event arrives.
