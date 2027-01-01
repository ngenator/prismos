# PrismOS

**PrismOS** (`MIT` license) is a custom, offline-first, SDK-extensible embedded Linux firmware, interactive browser simulator, developer CLI (`prismctl`), and anti-brick flashing toolkit for **Google Glass Explorer Edition** (`XE-C` 2 GB and `XE-B` 1 GB).

It rescues unsupported Glass hardware from dead vendor cloud services by running a minimal **Alpine Linux 3.25.1 `armv7` (musl)** userland on Google's proven **XE24 Linux 3.4.94** kernel, driven by a single lightweight static Rust runtime (`prismosd`) with a pure-software 640×360 LCoS prism compositor, an embedded **Lua 5.4** hot-reloadable SDK, and an open **Unix-socket JSON-RPC 2.0** IPC API for native apps in any language.

## Quick Start (Desktop Simulator — No Hardware Required)

```bash
# Run all unit & integration tests
cargo test --workspace

# Start the interactive browser simulator (http://localhost:8080)
# Companion Portal is served at http://localhost:8080/companion
cargo run -p prismosd -- --mode sim --apps-dir apps --data-dir sim-data

# Use prismctl against the running simulator
cargo run -p prismctl -- status
cargo run -p prismctl -- card send build "Build OK" "Static armv7 ELF verified" --accent green
cargo run -p prismctl -- gesture swipe_forward
cargo run -p prismctl -- screenshot shot.png
```

## Key Features

- **Offline-first & Cloud-Independent**: Classic Glass timeline (Home Clock, Notification Inbox, App Launcher, System Settings, 6-digit Pairing PIN overlay, Crash/Hang Recovery cards) with zero vendor cloud requirement.
- **Hybrid SDK (Trusted Developer Mode)**:
  - **Lua 5.4** isolated per-app VMs (`manifest.toml` + `main.lua`) with unrestricted access to UI, live timeline cards, persistent KV/file storage, modern TLS 1.3 HTTP (`ureq` + `rustls`), audio chimes, HAL telemetry, and camera-button hooks—protected by a soft execution-budget hang guard and recoverable Crash Cards.
  - **Unix-socket JSON-RPC 2.0** (`/run/prismos/ipc.sock`) for native processes in Rust, Python, Go, or C.
- **Declarative Glass Card DSL + 2D Canvas Escape Hatch**: High-contrast `Card`, `Metric` (with sparklines & progress bars), `List`, `Split`, `Composite`, and raw `Canvas` drawing commands rendered inside prism optical safe margins (`24px` X, `18px` Y).
- **Zero-Install Provisioning**: USB RNDIS (`172.16.42.1`) is trusted automatically; Wi-Fi LAN access requires a 6-digit pairing PIN displayed on the Glass prism; Dropbear SSH is key-only.
- **Dynamic Thermal & Power Scaling**: Automatically throttles frame rate `30 → 10 (≥52 °C / 300 MHz cap) → 1 (idle clock) → 0 (sleep)` to stay cool on OMAP4430.
- **Anti-Brick Firmware Pipeline**: Provenance-verified fetcher (`scripts/fetch.sh`), static `armv7-musl` cross-build (`scripts/build-firmware.sh`), byte-exact Android `boot.img` v0 packer (`prism-bootimg`) enforcing the 8 MiB partition cap, and `scripts/flash.sh` hard-blocking `xloader`, `bootloader`, and `fpga`.

## Repository Layout

| Path | Description |
| --- | --- |
| `crates/prism-bootimg` | Byte-accurate Android `boot.img` v0 unpacker/packer with 8 MiB guard |
| `crates/prism-hal` | Hardware traits, `LinuxHal` (XE24 fbdev/evdev/bq27520/thermal/Wi-Fi/ALSA), `SimHal` |
| `crates/prism-gfx` | 640×360 software RGBA compositor, embedded DejaVu fonts, Card DSL & Canvas |
| `crates/prism-sdk` | Lua 5.4 VM runtime (`mlua` vendored), `ureq`+`rustls`, Unix-socket JSON-RPC server |
| `crates/prism-core` | Timeline engine, thermal/power policy, Pairing PIN store, log broadcast hub |
| `crates/prismosd` | Main daemon (`--mode hardware`, `--mode sim`, `--mode headless`), Axum HTTP/WS, mDNS |
| `crates/prismctl` | Developer & provisioning CLI |
| `apps/` | Bundled editable Lua apps: `timer` (Timer & Stopwatch), `notes` (Notes & Teleprompter) |
| `examples/` | `lua-byo-feed`, `ipc-rust-monitor`, `ipc-python-notifier` |
| `web/` | Zero-CDN embedded Browser Simulator & Companion Portal |
| `firmware/`, `scripts/` | Alpine `armv7` initramfs/rootfs builder, `fetch.sh`, `build-firmware.sh`, `flash.sh` |

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [SDK Reference (Lua 5.4 + Unix-socket IPC)](docs/SDK.md)
- [Flashing & Anti-Brick Safety Guide](docs/FLASHING.md)
