# PrismOS Architecture

## Hardware Target & Constraints

- **SoC**: TI OMAP4430 (dual-core ARM Cortex-A9, `armv7-a`, `vfpv3-d16`, hard-float)
- **RAM**: 1 GB (`XE-B`) / 2 GB (`XE-C`) — runtime optimized with `opt-level = "s"`, `lto = "thin"`, pure-software 2D rendering, capped glyph cache
- **Display**: 640×360 additive LCoS prism behind iCE40 FPGA (`panel-notle-dpi`, `/dev/fb0`)
- **Kernel**: Proven stock Google XE24 Linux **3.4.94** (no `io_uring`, no OpenSSL dependency; uses `epoll` + `rustls`)
- **Thermal Cap**: OMAP4430 throttles to ~300 MHz under sustained load; `PrismEngine` scales UI FPS `30 → 10 (throttled) → 1 (idle clock) → 0 (sleep)`

## Crate Dependency Graph

```
prism-hal  (traits, LinuxHal, SimHal, GestureRecognizer)
   ▲
prism-gfx  (Canvas 640×360, FontAtlas, ScreenSpec DSL, DrawCmd)
   ▲
prism-sdk  (LuaRuntime 5.4 + hang guard, ureq+rustls, Unix-socket JSON-RPC 2.0)
   ▲
prism-core (PrismEngine timeline, Settings, TokenStore 6-digit PIN, LogHub)
   ▲
prismosd   (Axum HTTP/WS, embedded zero-CDN web UIs, mDNS, hardware/sim/headless)
```

Separate standalone binaries:
- `prism-bootimg`: Android Boot Image v0 parser/unpacker/packer (8 MiB hard bound).
- `prismctl`: HTTP provisioning & SDK developer CLI.

## v2-Ready HAL Extension Points

In addition to v1 real hardware backends (framebuffer display, evdev touchpad/buttons, `bq27520` battery, OMAP4 thermal zone, BCM4330 Wi-Fi, USB RNDIS, ALSA bone-conduction audio), `prism-hal` exposes clean traits with simulator mocks for:
- `ImuBackend` (MPU-9150 orientation & tilt-to-wake)
- `ProximityWinkBackend` (LTR-506 ambient lux & wink trigger)
- `MicBackend` (ALSA microphone capture)
- `CameraBackend` (OV5680 via TI Ducati DOMX/rpmsg)
- `BluetoothBackend` (BCM4330 UART / BlueZ)

## Auth & Security Model

- **USB RNDIS (`172.16.42.0/24`)**, loopback, and `--mode sim`: trusted automatically.
- **Wi-Fi LAN**: requires `Authorization: Bearer prism_...` obtained via `/api/v1/auth/pair/start` (shows 6-digit PIN solely on the Glass prism) and `/api/v1/auth/pair/verify`.
- **SSH**: Dropbear configured key-only (`-s -g`).
