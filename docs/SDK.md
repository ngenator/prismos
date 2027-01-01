# PrismOS SDK Reference

PrismOS uses **Trusted Developer Mode**: installed Lua apps and local IPC clients have unrestricted access to UI, network, storage, audio, and telemetry. Bugs are contained by per-app Lua VMs and a 500 ms / 4M-instruction execution-budget hook that transitions wedged apps into a recoverable **Crash/Hung Card** (Tap to hot-reload, Swipe down for Home).

## 1. Lua 5.4 Apps (`apps/<id>/manifest.toml` + `main.lua`)

### `manifest.toml`
```toml
id = "my-app"
name = "My App"
version = "0.1.0"
description = "Glanceable helper"
entry = "main.lua"
icon = "code"            # clock, timer, note, bell, wifi, battery, settings, alert, camera, code
enabled = true
background_tick_ms = 500
camera_hook = false
```

### Lifecycle Hooks
- `on_load()` — called on boot or hot-reload
- `on_tick(dt_ms)` — periodic update hook
- `on_render() -> table` — returns a `ScreenSpec` table built with `prism.ui.*`
- `on_gesture(name) -> bool` — `"tap"`, `"double_tap"`, `"swipe_forward"`, `"swipe_backward"`, `"swipe_down"`, `"long_press"`. Return `true` to consume.
- `on_message(payload)` — triggered by `POST /api/v1/apps/<id>/message`
- `on_camera_button()` — triggered by physical Camera button (when hooked)
- `on_unload()` — cleanup before reload

### `prism.*` API Table
- **UI**: `prism.ui.card(opts)`, `prism.ui.metric(opts)`, `prism.ui.list(opts)`, `prism.ui.composite(opts)`, `prism.ui.canvas(cmds, opts)`
- **Live Cards**: `prism.cards.publish(id, spec)`, `prism.cards.update(id, spec)`, `prism.cards.remove(id)`
- **Storage**: `prism.storage.get(k)`, `set(k, v)`, `delete(k)`, `keys()`, `read_file(path)`, `write_file(path)`
- **HTTP (TLS 1.3 via rustls)**: `prism.http.get(url, opts)`, `post(url, body, opts)`, `request(method, url, body, opts)`
- **JSON**: `prism.json.encode(v)`, `prism.json.decode(str)`
- **Audio**: `prism.audio.chime("tap"|"notify"|"success"|"alert"|"error"|"wake")`, `prism.audio.tone(freq_hz, ms)`
- **HAL**: `prism.hal.telemetry()`, `wifi()`, `imu()`, `ambient_lux()`, `time_ms()`, `clock_str()`
- **System / Log**: `prism.system.toast(msg)`, `notify(title, body)`, `exit_app()`, `prism.log.info|warn|error(msg)`

## 2. Native Unix-Socket JSON-RPC 2.0 IPC

Socket path: `/run/prismos/ipc.sock` (or `<data_dir>/ipc.sock` in desktop simulator mode). Messages are newline-delimited JSON.

Methods:
- `sdk.register` `{ "name": "my-tool" }`
- `events.subscribe` `{}` (streams `event.gesture`, `event.camera_button`)
- `card.publish` `{ "card_id": "...", "title": "...", "spec": <ScreenSpec>, "pinned": false }`
- `card.remove` `{ "card_id": "..." }`
- `ui.render` `{ "spec": <ScreenSpec> }`
- `notify.push` `{ "title": "...", "body": "..." }`
- `audio.chime` `{ "kind": "notify" }`
- `audio.tone` `{ "freq_hz": 880, "duration_ms": 120 }`
- `hal.telemetry` `{}`

See `examples/ipc-rust-monitor/` and `examples/ipc-python-notifier/` for runnable clients.
