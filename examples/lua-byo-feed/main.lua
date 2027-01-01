-- PrismOS SDK Example: BYO HTTP/JSON Live Card + Canvas Sparkline
-- Configure your own LAN/self-hosted JSON endpoint in `endpoint` below
-- or via prism.storage.set("endpoint", "http://192.168.1.10:9000/status").
-- Expected JSON: { "title": "Solar", "value": "4.2", "unit": "kW", "series": [1,2,3,4] }

local DEFAULT_ENDPOINT = "" -- Empty = offline demo series
local samples = { 2.1, 2.4, 2.9, 3.3, 3.1, 3.8, 4.2, 4.0 }
local current_title = "LOCAL TELEMETRY"
local current_value = "4.2"
local current_unit = "kW"
local source_label = "Offline demo mode (set endpoint to poll BYO API)"
local accum_ms = 0

local function refresh()
    local endpoint = prism.storage.get("endpoint") or DEFAULT_ENDPOINT
    if endpoint == "" then
        local last = samples[#samples] or 3.0
        local next_val = math.max(0.5, math.min(6.0, last + (math.sin(prism.hal.time_ms() / 1000.0) * 0.4)))
        table.insert(samples, next_val)
        if #samples > 16 then table.remove(samples, 1) end
        current_value = string.format("%.1f", next_val)
        source_label = "Offline demo mode (configure endpoint in Lua)"
    else
        local resp = prism.http.get(endpoint, { timeout_ms = 1800 })
        if resp.ok and resp.body then
            local ok, data = pcall(prism.json.decode, resp.body)
            if ok and type(data) == "table" then
                current_title = tostring(data.title or current_title)
                current_value = tostring(data.value or current_value)
                current_unit = tostring(data.unit or current_unit)
                if type(data.series) == "table" and #data.series > 1 then
                    samples = data.series
                end
                source_label = "Live from " .. endpoint
            else
                source_label = "JSON parse error from endpoint"
            end
        else
            source_label = "Offline / unreachable: " .. tostring(resp.error or resp.status)
        end
    end

    prism.cards.publish("feed", prism.ui.metric({
        title = current_title,
        value = current_value,
        unit = current_unit,
        subtitle = source_label,
        footer = "BYO Feed live card (examples/lua-byo-feed)",
        accent = "cyan",
        sparkline = samples,
    }))
end

function on_load()
    refresh()
end

function on_tick(dt_ms)
    accum_ms = accum_ms + dt_ms
    if accum_ms >= 5000 then
        accum_ms = 0
        refresh()
    end
end

function on_gesture(name)
    if name == "tap" then
        refresh()
        prism.audio.chime("tap")
        return true
    end
    return false
end

function on_render()
    return prism.ui.metric({
        title = current_title,
        value = current_value,
        unit = current_unit,
        subtitle = source_label,
        footer = "Tap: Refresh now  •  Swipe down: Home",
        accent = "cyan",
        sparkline = samples,
    })
end
