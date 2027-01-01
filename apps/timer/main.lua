-- PrismOS Bundled Lua App: Timer & Stopwatch
-- Dogfoods prism.ui, prism.cards, prism.audio, prism.storage, and on_tick.

local presets = { 60, 180, 300, 600 }
local preset_idx = 1
local mode = "timer" -- "timer" | "stopwatch"
local running = false
local remaining_ms = presets[1] * 1000
local elapsed_ms = 0
local last_published_sec = -1

local function fmt_time(ms)
    local total = math.max(0, math.floor(ms / 1000))
    local m = math.floor(total / 60)
    local s = total % 60
    return string.format("%02d:%02d", m, s)
end

local function sync_live_card()
    if not running then
        return
    end
    local sec = mode == "timer" and math.floor(remaining_ms / 1000) or math.floor(elapsed_ms / 1000)
    if sec == last_published_sec then
        return
    end
    last_published_sec = sec
    local total_ms = presets[preset_idx] * 1000
    local progress = mode == "timer" and (1.0 - (remaining_ms / total_ms)) or ((elapsed_ms % 60000) / 60000.0)
    prism.cards.publish("live", prism.ui.metric({
        title = mode == "timer" and "TIMER RUNNING" or "STOPWATCH",
        value = mode == "timer" and fmt_time(remaining_ms) or fmt_time(elapsed_ms),
        subtitle = "Tap Timer app to pause or reset",
        footer = "Live card from apps/timer/main.lua",
        accent = mode == "timer" and "amber" or "cyan",
        progress = progress,
    }))
end

function on_load()
    local saved = prism.storage.get("preset_idx")
    if saved and saved >= 1 and saved <= #presets then
        preset_idx = saved
        remaining_ms = presets[preset_idx] * 1000
    end
    prism.log.info("Timer app loaded")
end

function on_tick(dt_ms)
    if not running then
        return
    end
    if mode == "timer" then
        remaining_ms = remaining_ms - dt_ms
        if remaining_ms <= 0 then
            remaining_ms = 0
            running = false
            prism.audio.chime("success")
            prism.system.notify("Timer Done", string.format("%dm timer finished", math.floor(presets[preset_idx] / 60)))
            prism.cards.remove("live")
            last_published_sec = -1
            return
        end
    else
        elapsed_ms = elapsed_ms + dt_ms
    end
    sync_live_card()
end

function on_gesture(name)
    if name == "tap" then
        running = not running
        prism.audio.chime("tap")
        if running then
            last_published_sec = -1
            sync_live_card()
        else
            prism.cards.remove("live")
        end
        return true
    elseif name == "swipe_forward" then
        if mode == "timer" and not running then
            preset_idx = (preset_idx % #presets) + 1
            remaining_ms = presets[preset_idx] * 1000
            prism.storage.set("preset_idx", preset_idx)
            prism.audio.chime("tap")
            return true
        end
    elseif name == "swipe_backward" then
        mode = (mode == "timer") and "stopwatch" or "timer"
        running = false
        elapsed_ms = 0
        remaining_ms = presets[preset_idx] * 1000
        prism.cards.remove("live")
        prism.audio.chime("tap")
        return true
    elseif name == "long_press" then
        running = false
        elapsed_ms = 0
        remaining_ms = presets[preset_idx] * 1000
        prism.cards.remove("live")
        prism.system.toast("Reset")
        return true
    end
    return false
end

function on_render()
    local total_ms = presets[preset_idx] * 1000
    local val = mode == "timer" and fmt_time(remaining_ms) or fmt_time(elapsed_ms)
    local progress = mode == "timer" and (1.0 - (remaining_ms / total_ms)) or ((elapsed_ms % 60000) / 60000.0)
    local state_label = running and "RUNNING" or "PAUSED"
    local subtitle = string.format("%s  •  Preset: %dm  •  Swipe left: switch mode", state_label, math.floor(presets[preset_idx] / 60))
    return prism.ui.metric({
        title = mode == "timer" and "TIMER" or "STOPWATCH",
        value = val,
        subtitle = subtitle,
        footer = "Tap: Start/Pause  •  Right: Preset  •  Hold: Reset  •  Down: Home",
        accent = running and "green" or "cyan",
        progress = progress,
    })
end
