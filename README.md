# VORTEX

VORTEX is a cross-platform desktop download manager built with Tauri 2, Rust and React.

This repository currently contains **Phases 1 to 4**: the project architecture, SQLite persistence, the dashboard, a segmented downloader with pause, resume and cancel, a priority queue, automatic retries, scheduling and a global speed limit.

## Requirements

- Rust stable 1.94 or newer
- Node.js 22.12 or newer
- The [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform. On Debian/Ubuntu:
  `sudo apt install libwebkit2gtk-4.1-dev build-essential libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`

## Run

```bash
npm install
npm run tauri dev
```

## Build and test

```bash
npm run build                 # type-check and bundle the frontend
npm test                      # frontend tests
cd src-tauri
cargo build                   # Rust backend
cargo test                    # Rust tests
cargo clippy --all-targets
```

See [docs/architecture.md](docs/architecture.md) for the design.

For manual testing, `cargo run --example test_server` in `src-tauri` serves a few throttled files on `127.0.0.1:8765`.
