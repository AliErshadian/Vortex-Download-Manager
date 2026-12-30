# VORTEX

VORTEX is a cross-platform desktop download manager built with Tauri 2, Rust and React.

VORTEX downloads files over several connections, queues and schedules downloads, retries failures, limits bandwidth and can accept downloads from a paired browser extension.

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

See [docs/architecture.md](docs/architecture.md) for the design, [docs/browser-integration.md](docs/browser-integration.md) for the extension API, and [docs/browser-extensions.md](docs/browser-extensions.md) to install the Chrome, Firefox and Edge extensions.

For manual testing, `cargo run --example test_server` in `src-tauri` serves a few throttled files on `127.0.0.1:8765`.

## Benchmark

```bash
npm run bench            # 3 runs per scenario
npm run bench -- 1       # 1 run per scenario
```

The benchmark compares VORTEX with `curl` and a plain single-connection `reqwest` download against a local server that simulates latency and bandwidth limits.

## Packaging

| Platform | Command |
| --- | --- |
| Linux | `npm run build:linux` (deb and AppImage) |
| Windows | `npm run build:windows` (NSIS installer) |
| Windows from Linux | `npm run build:windows-cross` |
| macOS | `npm run build:macos` (app and dmg) |

Packages are written to `src-tauri/target/release/bundle`.

Cross-compiling the Windows installer from Linux needs `nsis`, `lld`, `llvm` and `clang`, plus:

```bash
cargo install --locked cargo-xwin
rustup target add x86_64-pc-windows-msvc
```

macOS builds must run on a Mac with the Xcode command line tools. `.github/workflows/release.yml` builds all three platforms on GitHub Actions.
