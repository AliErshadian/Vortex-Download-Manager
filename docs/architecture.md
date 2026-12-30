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
| `browser` | Local API for browser extensions |
| `utils` | Error type and time helpers |

## Transfers

Each download runs as one Tokio task (`engine/downloader.rs`). `add_download` validates and inspects the URL, stores the download and puts it in the queue.

### Segmented transfers

A download is split across connections (`engine/segmented.rs`) only when all of these hold:

- more than one connection is allowed, from the settings or the per-download override;
- the size is known and at least 2 MiB;
- the server supports byte ranges, confirmed with a real range request;
- the resource has a strong ETag or a Last-Modified value to tie the segments together.

Otherwise the download uses a single connection.

- Each connection claims a segment. A connection that finishes early takes over half of the largest remaining segment.
- Transfers use HTTP/1.1 so each range is a separate TCP connection. HTTP/2 would multiplex those ranges onto one connection.
- If the server answers 429 or 503 to an extra connection, that connection steps aside and the others finish the work. If the last remaining connection is rate-limited, that range is retried instead of failing the download. New range requests wait for `Retry-After`, or one second when the header is missing.
- A dropped or stalled range connection is retried from the last flushed offset without discarding the other connections' progress.
- Every range response must be `206` with exactly the requested `Content-Range`, the expected total size, a matching `Content-Length` and the same validator.
- Segments are written at their final offsets in a preallocated temporary file. Before the file is moved into place, VORTEX checks that the segments cover the whole file without gaps or overlaps and that all of them are complete.

### Progress and recovery

- Once a second, and whenever a transfer stops, written data is flushed to disk and the segment offsets are saved in one SQLite transaction.
- Pause stops the transfer and keeps the temporary file. Cancel stops it and deletes the file.
- Resume continues each segment from its saved offset. If the server no longer serves ranges or the file changed, the download starts over.
- Downloads that were running when VORTEX closed or crashed go back to the front of the queue on the next start. Downloads the user paused stay paused.
- A failed transfer keeps its partial file, and the user can resume it.
- On completion the length is checked, the SHA-256 is computed and compared with an optional expected value, and the file is renamed into place without overwriting an existing file.
- Add, pause, resume and cancel are serialized by one lock in `DownloadManager`.

### Queue, retries, scheduling and speed limit

A background task in `DownloadManager` runs every second and whenever a transfer ends.

- **Queue.** At most the configured number of downloads run at once. Waiting downloads start by priority (high, normal, low) and then by position, which the user can reorder.
- **Retries.** Network errors and transient HTTP statuses are retried with jittered exponential backoff, continuing from the saved progress. After 1 MiB of new progress the retry budget resets. Pause and cancel interrupt the wait.
- **Scheduling.** A download can have one schedule with a start time, an optional stop time and once, daily or weekly repetition. The download waits paused, is queued when the window opens and is paused again when it closes. Resuming a download by hand takes it out of the scheduler's control.
- **Speed limit.** All connections share one token bucket. Incoming data is admitted in small slices so the limit holds from the start.
- **Traffic.** Every received byte is counted and saved per UTC day in `traffic_daily`. VORTEX does not upload, so upload traffic stays at zero.

## Performance notes

- The SHA-256 of a download is computed on a background thread while the file is being written, following the contiguous written prefix. This overlaps hashing with the transfer and the final disk sync.
- Segment and stream writes are buffered in 1 MiB blocks.
- Speed samples are merged into 10 ms buckets.
- Release builds use thin LTO.
- Extra connections help when the server or path limits each connection. They do not raise throughput when a single connection already fills the link.

## Advanced features

- **Batch and lists.** Several links can be added at once. The download list exports to JSON and imports from JSON or a text file with one link per line. Credentials are never exported.
- **Authentication.** Basic and bearer credentials, and cookies from a browser extension, are encrypted per download and deleted when it completes or is cancelled.
- **Duplicates.** Adding a link already in the list asks, skips or allows it, depending on the setting.
- **File types.** A missing extension is filled in from the Content-Type, and the content signature is recorded when a download finishes.
- **Locations.** Each category can have its own folder. Temporary files can live in a separate folder; if that folder is on another filesystem, the finished file is copied next to the destination and then renamed into place.
- **Checksums.** Completed files can be re-verified against a SHA-256 value.
- **Notifications.** Desktop notifications report finished and failed downloads.
- **Browser integration.** See [browser-integration.md](browser-integration.md).

Clipboard monitoring is intentionally not implemented.

## Persistence

SQLite runs in WAL mode with foreign keys enabled. Migrations in `src-tauri/src/database/migrations` are embedded at compile time and applied on startup.

Tables: `downloads`, `download_segments`, `download_categories`, `download_history`, `application_settings`, `scheduled_downloads`, `download_queue`, `traffic_daily` and `download_credentials`.

- Creating a download inserts its segments, queue entry and history entry in one transaction.
- Status changes and their history entries are written in one transaction.
- Progress checkpoints update the download and its segment together.
- Write transactions use `BEGIN IMMEDIATE` so concurrent transfers do not fail on lock upgrades.
- On startup, downloads left in `connecting` or `downloading` are moved to `paused`.
- `download_history` records status changes and the bytes transferred since the previous one.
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
