-- PrismOS Bundled Lua App: Notes & Teleprompter
-- Persists notes locally in prism.storage and accepts pushes via on_message().

local notes = {}
local current_idx = 1
local scroll_offset = 1
local scrolling = false
local accum_ms = 0

local function default_notes()
    return {
        {
            title = "Welcome to PrismOS",
            body = "Your Glass Explorer Edition now runs offline-first embedded Linux with zero proprietary cloud dependency. Tap here to toggle teleprompter auto-scroll, or push custom notes from the Web Companion portal and prismctl.",
        },
        {
            title = "Demo Talk Script",
            body = "Slide 1: Google Glass hardware is still remarkable: OMAP4430, LCoS prism, bone-conduction audio. Slide 2: PrismOS swaps dead cloud services for Alpine Linux, Rust, and a hot-reloadable Lua 5.4 SDK. Slide 3: Build once in the simulator, push over Wi-Fi.",
        },
    }
end

local function save_notes()
    prism.storage.set("notes", notes)
end

function on_load()
    local saved = prism.storage.get("notes")
    if saved and #saved > 0 then
        notes = saved
    else
        notes = default_notes()
        save_notes()
    end
end

function on_message(payload)
    if type(payload) == "table" and payload.title and payload.body then
        table.insert(notes, 1, { title = tostring(payload.title), body = tostring(payload.body) })
        current_idx = 1
        scroll_offset = 1
        save_notes()
        prism.audio.chime("notify")
        prism.system.toast("Note saved: " .. tostring(payload.title))
    end
end

function on_camera_button()
    scrolling = not scrolling
    prism.system.toast(scrolling and "Teleprompter ON" or "Teleprompter PAUSED")
end

function on_tick(dt_ms)
    if not scrolling then
        return
    end
    accum_ms = accum_ms + dt_ms
    if accum_ms >= 350 then
        accum_ms = 0
        local note = notes[current_idx]
        if note then
            local next_space = string.find(note.body, " ", scroll_offset)
            if next_space and next_space < #note.body then
                scroll_offset = next_space + 1
            else
                scroll_offset = 1
                scrolling = false
            end
        end
    end
end

function on_gesture(name)
    if #notes == 0 then
        return false
    end
    if name == "tap" then
        scrolling = not scrolling
        prism.audio.chime("tap")
        return true
    elseif name == "swipe_forward" then
        current_idx = (current_idx % #notes) + 1
        scroll_offset = 1
        scrolling = false
        prism.audio.chime("tap")
        return true
    elseif name == "swipe_backward" then
        current_idx = current_idx - 1
        if current_idx < 1 then current_idx = #notes end
        scroll_offset = 1
        scrolling = false
        prism.audio.chime("tap")
        return true
    elseif name == "long_press" then
        scroll_offset = 1
        scrolling = false
        prism.system.toast("Returned to top")
        return true
    end
    return false
end

function on_render()
    local note = notes[current_idx] or { title = "No notes", body = "Push a note via Companion UI." }
    local slice = string.sub(note.body, scroll_offset)
    local prog = #note.body > 0 and (scroll_offset - 1) / #note.body or 0
    return prism.ui.card({
        title = note.title,
        subtitle = string.format("NOTE %d OF %d  •  %s", current_idx, #notes, scrolling and "SCROLLING" or "PAUSED"),
        body = slice,
        footer = "Tap: Auto-scroll  •  Swipe: Next/Prev note  •  Down: Home",
        accent = scrolling and "green" or "cyan",
        icon = "note",
        progress = prog,
    })
end
